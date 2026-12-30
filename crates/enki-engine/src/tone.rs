//! Fused per-pixel tone & color kernel over 64-pixel structure-of-arrays chunks.
#![allow(clippy::needless_range_loop)]

use enki_core::color::{grading_wheel_to_oklab_ab, hue_band_weight, white_balance_gains};
use enki_core::curve::MonotoneSpline;
use enki_core::local::{LocalSliders, Mask};
use enki_core::lut::Lut3D;
use enki_core::recipe::{EditRecipe, HslChannel, LutPlacement};

use crate::math::*;

pub const N: usize = 64;
pub type Lane = [f32; N];

const EV_R: usize = 0;
const EV_G: usize = 1;
const EV_B: usize = 2;
const CONTRAST: usize = 3;
const HIGHLIGHTS: usize = 4;
const SHADOWS: usize = 5;
const WHITES: usize = 6;
const BLACKS: usize = 7;
const SATURATION: usize = 8;
const HUE: usize = 9;
const TEXTURE: usize = 10;
const CLARITY: usize = 11;
const DEHAZE: usize = 12;
const SHARPEN: usize = 13;
const SHOULDER: usize = 14;
const NP: usize = 15;

/// Spatial maps a render needs from the base stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Needs {
    pub region: bool,
    pub clarity: bool,
    pub texture: bool,
    pub haze: bool,
    pub sharpen: bool,
}

impl Needs {
    pub fn union(self, o: Self) -> Self {
        Self {
            region: self.region || o.region,
            clarity: self.clarity || o.clarity,
            texture: self.texture || o.texture,
            haze: self.haze || o.haze,
            sharpen: self.sharpen || o.sharpen,
        }
    }

    pub fn covers(self, o: Self) -> bool {
        self.union(o) == self
    }
}

/// One chunk of pixels plus the auxiliary maps sampled for it.
#[repr(align(32))]
pub struct Chunk {
    pub r: Lane,
    pub g: Lane,
    pub b: Lane,
    /// `log2` luminance minus its edge-aware base, for tonal regions, clarity, and texture.
    pub d_region: Lane,
    pub d_clarity: Lane,
    pub d_texture: Lane,
    /// Haze density `0..=1`.
    pub haze: Lane,
    pub sharp: Lane,
    pub alpha: Vec<Lane>,
}

impl Chunk {
    pub fn new(masks: usize) -> Self {
        Self {
            r: [0.0; N],
            g: [0.0; N],
            b: [0.0; N],
            d_region: [0.0; N],
            d_clarity: [0.0; N],
            d_texture: [0.0; N],
            haze: [0.0; N],
            sharp: [0.0; N],
            alpha: vec![[0.0; N]; masks],
        }
    }
}

struct MaskTone {
    delta: [f32; NP],
    curve: Option<Box<[f32; 1025]>>,
}

struct Grading {
    ab: [[f32; 2]; 4],
    lum: [f32; 4],
    pivot: f32,
    lo: f32,
    inv_sh: f32,
    hi0: f32,
    inv_hi: f32,
    inv_mid: f32,
}

struct PointShift {
    lab: [f32; 3],
    hue: f32,
    sat: f32,
    lum: f32,
    inner: f32,
    inv: f32,
}

struct HueTable {
    dh: [f32; 257],
    ds: [f32; 257],
    dl: [f32; 257],
}

/// Per-recipe constants; `eval` is the only per-pixel code.
pub struct Tone<'a> {
    base: [f32; NP],
    masks: Vec<MaskTone>,
    needs: Needs,
    gain: bool,
    contrast: bool,
    region: bool,
    shoulder: bool,
    curves: Option<Box<[[f32; 1025]; 3]>>,
    color: bool,
    hsl: Option<Box<HueTable>>,
    bw: bool,
    vibrance: f32,
    skin: Box<[f32; 257]>,
    sat_or_hue: bool,
    points: Vec<PointShift>,
    grading: Option<Grading>,
    lut: Option<(Cube<'a>, LutPlacement, f32)>,
    airlight: [f32; 3],
    sharpen_limit: f32,
}

fn pad_lut(src: &[f32; 1024]) -> [f32; 1025] {
    std::array::from_fn(|i| src[i.min(1023)])
}

fn ev_gains(ev: f32, temp: f32, tint: f32) -> [f32; 3] {
    if temp == 0.0 && tint == 0.0 {
        return [ev; 3];
    }
    white_balance_gains(temp, tint).map(|g| g.log2() + ev)
}

fn local_delta(s: &LocalSliders) -> [f32; NP] {
    let mut d = [0.0; NP];
    let ev = ev_gains(s.exposure, s.temp, s.tint);
    d[EV_R..=EV_B].copy_from_slice(&ev);
    d[CONTRAST] = s.contrast / 100.0 * 0.72;
    d[HIGHLIGHTS] = s.highlights / 100.0;
    d[SHADOWS] = s.shadows / 100.0;
    d[WHITES] = s.whites / 100.0;
    d[BLACKS] = s.blacks / 100.0;
    d[SATURATION] = s.saturation / 100.0;
    d[HUE] = (s.hue / 100.0 * 60.0).to_radians();
    d[TEXTURE] = s.texture / 100.0;
    d[CLARITY] = s.clarity / 100.0;
    d[DEHAZE] = s.dehaze / 100.0;
    d[SHARPEN] = s.sharpness / 100.0 * 1.5;
    d[SHOULDER] = s.exposure;
    d
}

impl<'a> Tone<'a> {
    /// `masks` must be the masks whose alphas fill `Chunk::alpha`, in the same order.
    pub fn new(
        recipe: &EditRecipe,
        masks: &[&Mask],
        lut: Option<&'a Lut3D>,
        airlight: [f32; 3],
    ) -> Self {
        let l = &recipe.light;
        let c = &recipe.color;
        let mut base = [0.0; NP];
        base[EV_R..=EV_B].copy_from_slice(&ev_gains(l.exposure, c.temp, c.tint));
        base[CONTRAST] = 1.0 + l.contrast / 100.0 * 0.72;
        base[HIGHLIGHTS] = l.highlights / 100.0;
        base[SHADOWS] = l.shadows / 100.0;
        base[WHITES] = l.whites / 100.0;
        base[BLACKS] = l.blacks / 100.0;
        base[SATURATION] = 1.0 + c.saturation / 100.0;
        base[TEXTURE] = recipe.effects.texture / 100.0;
        base[CLARITY] = recipe.effects.clarity / 100.0;
        base[DEHAZE] = recipe.effects.dehaze / 100.0;
        base[SHARPEN] = recipe.detail.sharpen_amount / 100.0 * 2.0;
        base[SHOULDER] = l.exposure;

        let masks: Vec<MaskTone> = masks
            .iter()
            .map(|m| MaskTone {
                delta: local_delta(&m.sliders),
                curve: m.has_curve().then(|| {
                    let spline = MonotoneSpline::new(&m.curve);
                    Box::new(std::array::from_fn(|i| {
                        spline.eval(i.min(1023) as f32 / 1023.0)
                    }))
                }),
            })
            .collect();
        let local = |i: usize| masks.iter().any(|m| m.delta[i] != 0.0);
        let any = |i: usize, neutral: f32| base[i] != neutral || local(i);

        let gain = any(EV_R, 0.0) || any(EV_G, 0.0) || any(EV_B, 0.0);
        let region =
            any(HIGHLIGHTS, 0.0) || any(SHADOWS, 0.0) || any(WHITES, 0.0) || any(BLACKS, 0.0);
        let needs = Needs {
            region,
            clarity: any(CLARITY, 0.0),
            texture: any(TEXTURE, 0.0),
            haze: any(DEHAZE, 0.0),
            sharpen: any(SHARPEN, 0.0),
        };

        let hsl = (!recipe.hsl.is_identity()).then(|| Box::new(hue_table(recipe)));
        let vibrance = c.vibrance / 100.0;
        let sat_or_hue = any(SATURATION, 1.0) || local(HUE);
        let grading = grading(recipe);
        let points: Vec<PointShift> = recipe
            .point_colors
            .iter()
            .filter(|p| !p.is_identity())
            .map(|p| {
                let outer = 0.015 + p.range / 100.0 * 0.20;
                let inner = outer * (1.0 - p.falloff / 100.0 * 0.95);
                PointShift {
                    lab: p.lab,
                    hue: (p.hue / 100.0 * 60.0).to_radians(),
                    sat: p.sat / 100.0,
                    lum: p.lum / 100.0 * 0.25,
                    inner,
                    inv: 1.0 / (outer - inner).max(1e-4),
                }
            })
            .collect();
        let strength = (recipe.lut.intensity / 100.0).clamp(0.0, 2.0);

        Self {
            gain,
            contrast: any(CONTRAST, 1.0),
            region,
            shoulder: base[SHOULDER] > 0.0 || masks.iter().any(|m| m.delta[SHOULDER] > 0.0),
            curves: (!recipe.curves.is_identity())
                .then(|| Box::new(recipe.curves.bake_rgb_luts().each_ref().map(pad_lut))),
            color: vibrance != 0.0
                || sat_or_hue
                || hsl.is_some()
                || grading.is_some()
                || !points.is_empty(),
            bw: recipe.hsl.bw_mix,
            hsl,
            vibrance,
            skin: Box::new(std::array::from_fn(|i| {
                1.0 - 0.55 * hue_band_weight(i as f32 * (360.0 / 256.0), 50.0, 28.0)
            })),
            sat_or_hue,
            points,
            grading,
            lut: lut
                .filter(|_| strength > 1e-4)
                .map(|l| (Cube::new(l), recipe.lut.placement, strength)),
            airlight,
            sharpen_limit: (1.0 - recipe.detail.sharpen_detail / 100.0) * 14.0,
            base,
            masks,
            needs,
        }
    }

    pub fn needs(&self) -> Needs {
        self.needs
    }

    /// Evaluates a chunk in place (linear sRGB in, unclamped linear sRGB out).
    pub fn eval(&self, c: &mut Chunk) {
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: AVX2 support was just checked at runtime.
            unsafe { self.eval_avx2(c) };
            return;
        }
        self.eval_body(c);
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    fn eval_avx2(&self, c: &mut Chunk) {
        self.eval_body(c);
    }

    pub fn eval_one(&self, rgb: [f32; 3]) -> [f32; 3] {
        let mut c = Chunk::new(self.masks.len());
        c.r = [rgb[0]; N];
        c.g = [rgb[1]; N];
        c.b = [rgb[2]; N];
        self.eval(&mut c);
        [c.r[0], c.g[0], c.b[0]]
    }

    #[inline(always)]
    fn eval_body(&self, c: &mut Chunk) {
        let mut p: [Lane; NP] = self.base.map(|v| [v; N]);
        for (m, a) in self.masks.iter().zip(&c.alpha) {
            for (lane, &d) in p.iter_mut().zip(&m.delta) {
                if d != 0.0 {
                    for i in 0..N {
                        lane[i] += d * a[i];
                    }
                }
            }
        }

        let point_src = (!self.points.is_empty()).then(|| {
            let mut lab = [[0.0; N]; 3];
            for i in 0..N {
                let v = oklab(c.r[i], c.g[i], c.b[i]);
                lab[0][i] = v[0];
                lab[1][i] = v[1];
                lab[2][i] = v[2];
            }
            lab
        });

        if self.needs.haze {
            let [ar, ag, ab] = self.airlight;
            for i in 0..N {
                let amt = p[DEHAZE][i];
                let t = fmax(1.0 - fmax(amt, 0.0) * 0.95 * c.haze[i], 0.12);
                let inv = 1.0 / t;
                let fog = fmax(-amt, 0.0) * (0.12 + 0.5 * c.haze[i]);
                let keep = 1.0 - fog;
                let f = |v: f32, a: f32| fmax((v - a) * inv + a, 0.0) * keep + a * fog;
                c.r[i] = f(c.r[i], ar);
                c.g[i] = f(c.g[i], ag);
                c.b[i] = f(c.b[i], ab);
            }
        }

        if self.needs.clarity || self.needs.texture {
            for i in 0..N {
                let y = fmax(luma(c.r[i], c.g[i], c.b[i]), 0.0);
                let q = fmin(y, 1.0).sqrt();
                let mid = 0.35 + 2.6 * q * (1.0 - q);
                let dc = c.d_clarity[i];
                let dt = c.d_texture[i];
                let dc = dc / (1.0 + 0.45 * dc.abs());
                let dt = dt / (1.0 + 0.8 * dt.abs());
                let ev = (p[CLARITY][i] * 0.85 * dc + p[TEXTURE][i] * 0.9 * dt) * mid;
                let g = exp2(ev);
                c.r[i] *= g;
                c.g[i] *= g;
                c.b[i] *= g;
            }
        }

        if self.needs.sharpen {
            for i in 0..N {
                let y = fmax(luma(c.r[i], c.g[i], c.b[i]), 0.0);
                let q = y.sqrt() + 0.02;
                let s = c.sharp[i];
                let s = s / (1.0 + self.sharpen_limit * s.abs());
                let g = fmax(1.0 + p[SHARPEN][i] * s / q, 0.1);
                let g = fmin(g * g, 8.0);
                c.r[i] *= g;
                c.g[i] *= g;
                c.b[i] *= g;
            }
        }

        if let Some((lut, LutPlacement::Profile, k)) = &self.lut {
            apply_lut(c, lut, *k);
        }

        if self.gain && self.masks.is_empty() {
            let g = [EV_R, EV_G, EV_B].map(|k| exp2(self.base[k]));
            for i in 0..N {
                c.r[i] *= g[0];
                c.g[i] *= g[1];
                c.b[i] *= g[2];
            }
        } else if self.gain {
            for i in 0..N {
                c.r[i] *= exp2(p[EV_R][i]);
                c.g[i] *= exp2(p[EV_G][i]);
                c.b[i] *= exp2(p[EV_B][i]);
            }
        }

        if self.contrast {
            for lane in [&mut c.r, &mut c.g, &mut c.b] {
                for i in 0..N {
                    let v = lane[i];
                    let e = fmax(p[CONTRAST][i], 0.1) * log2(fmax(v.abs(), 1e-7) * (1.0 / 0.18));
                    lane[i] = (0.18 * exp2(e)).copysign(v);
                }
            }
        }

        if self.region {
            for i in 0..N {
                let y = fmax(luma(c.r[i], c.g[i], c.b[i]), 1e-7);
                let yb = y * exp2(-c.d_region[i]);
                let q = fmin(yb.sqrt(), 1.2);
                let ts = 1.0 - sat(q * (1.0 / 0.60));
                let th = sat((q - 0.35) * (1.0 / 0.65));
                let tw = sat((q - 0.62) * (1.0 / 0.38));
                let g = exp2(
                    p[SHADOWS][i] * 1.45 * ts * ts
                        + p[HIGHLIGHTS][i] * 1.25 * th * th
                        + p[WHITES][i] * 1.10 * tw * tw,
                );
                let tb = 1.0 - sat(y.sqrt() * (1.0 / 0.36));
                let lift = p[BLACKS][i] * 0.045 * tb * tb;
                c.r[i] = fmax(c.r[i] * g + lift, 0.0);
                c.g[i] = fmax(c.g[i] * g + lift, 0.0);
                c.b[i] = fmax(c.b[i] * g + lift, 0.0);
            }
        }

        if self.shoulder {
            const K: f32 = 0.72;
            for lane in [&mut c.r, &mut c.g, &mut c.b] {
                for i in 0..N {
                    let v = lane[i];
                    let over = fmax(v - K, 0.0) * (1.0 / (1.0 - K));
                    let soft = K + (1.0 - K) * (over / (1.0 + over)) * 1.25;
                    let s = if v > K { fmin(soft, v) } else { v };
                    lane[i] = v + (s - v) * sat(p[SHOULDER][i]);
                }
            }
        }

        if let Some(luts) = &self.curves {
            for (lane, lut) in [&mut c.r, &mut c.g, &mut c.b].into_iter().zip(luts.iter()) {
                curve_lane(lane, lut, None);
            }
        }
        for (m, a) in self.masks.iter().zip(&c.alpha) {
            if let Some(lut) = &m.curve {
                for lane in [&mut c.r, &mut c.g, &mut c.b] {
                    curve_lane(lane, lut, Some(a));
                }
            }
        }

        if self.color {
            self.color_stage(c, &p, point_src.as_ref());
        }

        if let Some((lut, LutPlacement::Look, k)) = &self.lut {
            apply_lut(c, lut, *k);
        }
    }

    #[inline(always)]
    fn color_stage(&self, c: &mut Chunk, p: &[Lane; NP], point_src: Option<&[Lane; 3]>) {
        let mut l = [0.0; N];
        let mut a = [0.0; N];
        let mut b = [0.0; N];
        for i in 0..N {
            let lab = oklab(c.r[i], c.g[i], c.b[i]);
            l[i] = lab[0];
            a[i] = lab[1];
            b[i] = lab[2];
        }

        if let Some(src) = point_src {
            for pt in &self.points {
                for i in 0..N {
                    let dl = (src[0][i] - pt.lab[0]) * 0.45;
                    let da = src[1][i] - pt.lab[1];
                    let db = src[2][i] - pt.lab[2];
                    let d = (dl * dl + da * da + db * db).sqrt();
                    let w = 1.0 - smooth01((d - pt.inner) * pt.inv);
                    let (s, co) = sin_cos(pt.hue * w);
                    let k = fmax(1.0 + pt.sat * w, 0.0);
                    let na = (a[i] * co - b[i] * s) * k;
                    let nb = (a[i] * s + b[i] * co) * k;
                    a[i] = na;
                    b[i] = nb;
                    l[i] = fmax(l[i] + pt.lum * w, 0.0);
                }
            }
        }

        let mut chroma = [0.0; N];
        let mut bin = [0u32; N];
        let mut frac = [0.0; N];
        if self.hsl.is_some() || self.vibrance != 0.0 {
            for i in 0..N {
                chroma[i] = (a[i] * a[i] + b[i] * b[i]).sqrt();
                let h = fmin(hue_turn(b[i], a[i]) * 256.0, 255.999);
                let (hi, hf) = floor_pos(h);
                bin[i] = hi & 255;
                frac[i] = h - hf;
            }
        }

        if let Some(t) = &self.hsl {
            let mut dh = [0.0; N];
            let mut ds = [0.0; N];
            let mut dl = [0.0; N];
            for i in 0..N {
                let k = (bin[i] & 255) as usize;
                let f = frac[i];
                dh[i] = t.dh[k] + (t.dh[k + 1] - t.dh[k]) * f;
                ds[i] = t.ds[k] + (t.ds[k + 1] - t.ds[k]) * f;
                dl[i] = t.dl[k] + (t.dl[k + 1] - t.dl[k]) * f;
            }
            for i in 0..N {
                let gate = sat(chroma[i] * (1.0 / 0.035));
                let (s, co) = sin_cos(dh[i] * gate);
                let k = fmin(fmax(1.0 + ds[i], 0.0), 0.45 / fmax(chroma[i], 1e-5));
                let k = if ds[i] > 0.0 { fmax(k, 1.0) } else { k };
                let na = (a[i] * co - b[i] * s) * k;
                let nb = (a[i] * s + b[i] * co) * k;
                a[i] = na;
                b[i] = nb;
                l[i] = fmax(l[i] + dl[i] * gate, 0.0);
            }
        }

        if self.sat_or_hue || self.vibrance != 0.0 {
            let mut skin = [1.0; N];
            if self.vibrance != 0.0 {
                for i in 0..N {
                    let k = (bin[i] & 255) as usize;
                    skin[i] = self.skin[k] + (self.skin[k + 1] - self.skin[k]) * frac[i];
                }
            }
            for i in 0..N {
                let low = fmax(1.0 - sat(chroma[i] * (1.0 / 0.22)), 0.15);
                let vib = fmax(1.0 + self.vibrance * 0.85 * low * skin[i], 0.0);
                let k = fmax(p[SATURATION][i], 0.0) * vib;
                let (s, co) = sin_cos(p[HUE][i]);
                let na = (a[i] * co - b[i] * s) * k;
                let nb = (a[i] * s + b[i] * co) * k;
                a[i] = na;
                b[i] = nb;
            }
        }

        if self.bw {
            a = [0.0; N];
            b = [0.0; N];
        }

        if let Some(g) = &self.grading {
            for i in 0..N {
                let li = sat(l[i]);
                let w_sh = 1.0 - smooth01((li - g.lo) * g.inv_sh);
                let w_hi = smooth01((li - g.hi0) * g.inv_hi);
                let w_mid = smooth01(1.0 - ((li - g.pivot) * g.inv_mid).abs());
                let w = [w_sh, w_mid, w_hi, 1.0];
                let tint = fmax(fmin(li * 7.5, 1.0) * fmin((1.0 - li) * 5.0, 1.0), 0.12);
                let lum = fmax(4.0 * li * (1.0 - li), 0.05);
                let mut da = 0.0;
                let mut db = 0.0;
                let mut dl = 0.0;
                for k in 0..4 {
                    da += w[k] * g.ab[k][0];
                    db += w[k] * g.ab[k][1];
                    dl += w[k] * g.lum[k];
                }
                a[i] += da * tint;
                b[i] += db * tint;
                l[i] = fmax(l[i] + dl * lum, 0.0);
            }
        }

        for i in 0..N {
            let l_ = l[i] + 0.396_337_78 * a[i] + 0.215_803_76 * b[i];
            let m_ = l[i] - 0.105_561_346 * a[i] - 0.063_854_17 * b[i];
            let s_ = l[i] - 0.089_484_18 * a[i] - 1.291_485_5 * b[i];
            let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
            c.r[i] = 4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_94 * s3;
            c.g[i] = -1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_38 * s3;
            c.b[i] = -0.004_196_086_3 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3;
        }
    }
}

#[inline(always)]
fn curve_lane(lane: &mut Lane, lut: &[f32; 1025], alpha: Option<&Lane>) {
    let mut e = [0.0; N];
    for i in 0..N {
        e[i] = srgb_encode(lane[i]) * 1023.0;
    }
    for v in &mut e {
        let (k, kf) = floor_pos(*v);
        let k = (k as usize).min(1023);
        *v = lut[k] + (lut[k + 1] - lut[k]) * (*v - kf);
    }
    match alpha {
        None => {
            for i in 0..N {
                lane[i] = srgb_decode(e[i]);
            }
        }
        Some(a) => {
            for i in 0..N {
                lane[i] += (srgb_decode(e[i]) - lane[i]) * a[i];
            }
        }
    }
}

/// Borrowed 3D LUT with its lookup constants resolved.
struct Cube<'a> {
    data: &'a [[f32; 3]],
    min: [f32; 3],
    scale: [f32; 3],
    top: f32,
    size: u32,
}

impl<'a> Cube<'a> {
    fn new(lut: &'a Lut3D) -> Self {
        let top = (lut.size - 1) as f32;
        Self {
            data: &lut.data,
            min: lut.domain_min,
            scale: std::array::from_fn(|c| top / (lut.domain_max[c] - lut.domain_min[c])),
            top,
            size: lut.size as u32,
        }
    }

    /// Tetrahedral interpolation: walks from the cell origin to its far corner, largest axis first.
    #[inline(always)]
    fn sample(&self, rgb: [&Lane; 3]) -> [Lane; 3] {
        let (sg, sb) = (self.size, self.size * self.size);
        let mut cell = [[0u32; N]; 3];
        let mut frac = [[0.0; N]; 3];
        for c in 0..3 {
            for i in 0..N {
                let v = (rgb[c][i] - self.min[c]) * self.scale[c];
                let v = fmin(fmax(v, 0.0), self.top);
                let (k, kf) = floor_pos(v);
                cell[c][i] = k.min(self.size - 2);
                frac[c][i] = v - fmin(kf, self.top - 1.0);
            }
        }
        let mut at = [[0u32; N]; 4];
        let mut weight = [[0.0; N]; 4];
        for i in 0..N {
            let (r, g, b) = (frac[0][i], frac[1][i], frac[2][i]);
            let hi = fmax(fmax(r, g), b);
            let lo = fmin(fmin(r, g), b);
            let mid = fmax(fmin(r, g), fmin(fmax(r, g), b));
            let gb = if g >= b { sg } else { sb };
            let first = if (r >= g) & (r >= b) { 1 } else { gb };
            let rg = if g <= r { sg } else { 1 };
            let last = if (b <= r) & (b <= g) { sb } else { rg };
            let near = cell[0][i] + cell[1][i] * sg + cell[2][i] * sb;
            let far = near + 1 + sg + sb;
            at[0][i] = near;
            at[1][i] = near + first;
            at[2][i] = far - last;
            at[3][i] = far;
            weight[0][i] = 1.0 - hi;
            weight[1][i] = hi - mid;
            weight[2][i] = mid - lo;
            weight[3][i] = lo;
        }
        let mut out = [[0.0; N]; 3];
        for (at, weight) in at.iter().zip(&weight) {
            for i in 0..N {
                let p = self.data[at[i] as usize];
                out[0][i] += p[0] * weight[i];
                out[1][i] += p[1] * weight[i];
                out[2][i] += p[2] * weight[i];
            }
        }
        out
    }
}

#[inline(always)]
fn apply_lut(c: &mut Chunk, lut: &Cube<'_>, k: f32) {
    let mut lanes = [&mut c.r, &mut c.g, &mut c.b];
    for lane in &mut lanes {
        for i in 0..N {
            lane[i] = srgb_encode(lane[i]);
        }
    }
    let graded = lut.sample([&*lanes[0], &*lanes[1], &*lanes[2]]);
    for (lane, graded) in lanes.into_iter().zip(&graded) {
        for i in 0..N {
            lane[i] = srgb_decode(lane[i] + (graded[i] - lane[i]) * k);
        }
    }
}

fn hue_table(recipe: &EditRecipe) -> HueTable {
    let mut t = HueTable {
        dh: [0.0; 257],
        ds: [0.0; 257],
        dl: [0.0; 257],
    };
    for bin in 0..257 {
        let hue = (bin % 256) as f32 * (360.0 / 256.0);
        let (mut dh, mut ds, mut dl, mut sum) = (0.0, 0.0, 0.0, 0.0_f32);
        for ch in HslChannel::ALL {
            let b = recipe.hsl.bands[ch.index()];
            let w = hue_band_weight(hue, ch.oklch_hue_deg(), 46.0);
            dh += b.hue / 100.0 * w;
            ds += b.saturation / 100.0 * w;
            dl += b.luminance / 100.0 * w;
            sum += w;
        }
        let norm = sum.max(1.0);
        t.dh[bin] = (dh / norm * 32.0).to_radians();
        t.ds[bin] = ds / norm;
        t.dl[bin] = dl / norm * 0.20;
    }
    t
}

fn grading(recipe: &EditRecipe) -> Option<Grading> {
    let g = &recipe.grading;
    if g.is_identity() {
        return None;
    }
    let wheels = [g.shadows, g.midtones, g.highlights, g.global];
    let pivot = 0.50 - g.balance / 100.0 * 0.20;
    let spread = 0.16 + g.blending / 100.0 * 0.34;
    let lo = (pivot - spread).max(0.0);
    let sh1 = (pivot + spread * 0.40).min(0.98);
    let hi0 = (pivot - spread * 0.40).max(0.02);
    let hi1 = (pivot + spread).min(1.0);
    Some(Grading {
        ab: wheels.map(|w| grading_wheel_to_oklab_ab(w.hue, w.sat)),
        lum: std::array::from_fn(|i| wheels[i].lum / 100.0 * if i == 3 { 0.18 } else { 0.20 }),
        pivot,
        lo,
        inv_sh: 1.0 / (sh1 - lo).max(1e-3),
        hi0,
        inv_hi: 1.0 / (hi1 - hi0).max(1e-3),
        inv_mid: 1.0 / (spread * 1.15).max(0.15),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use enki_core::lut::BuiltinLut;

    #[test]
    fn lane_lut_sampling_matches_the_reference_sampler() {
        let mut wide = Lut3D::from_fn("Wide", 5, |[r, g, b]| [g * b, (r - b).abs(), r * r]);
        wide.domain_min = [-0.5, 0.0, 0.1];
        wide.domain_max = [1.5, 0.8, 2.0];
        let tiny = Lut3D::from_fn("Tiny", 2, |[r, g, b]| [b, r, g]);
        let steps = [-0.2, 0.0, 0.03, 0.25, 0.4999, 0.5, 0.77, 0.9999, 1.0, 1.3];
        let points: Vec<[f32; 3]> = (0..1000)
            .map(|i| [steps[i % 10], steps[i / 10 % 10], steps[i / 100]])
            .collect();
        for lut in [&Lut3D::builtin(BuiltinLut::KodakWarm), &wide, &tiny] {
            let cube = Cube::new(lut);
            for part in points.chunks(N) {
                let lane = |c: usize| -> Lane {
                    std::array::from_fn(|i| part.get(i).map_or(0.0, |p| p[c]))
                };
                let out = cube.sample([&lane(0), &lane(1), &lane(2)]);
                for (i, &p) in part.iter().enumerate() {
                    let want = lut.sample_tetrahedral(p);
                    for c in 0..3 {
                        let got = out[c][i];
                        assert!((got - want[c]).abs() < 2e-6, "{p:?}: {got} vs {want:?}");
                    }
                }
            }
        }
    }
}
