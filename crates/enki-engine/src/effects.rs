//! Post-crop vignette, output gamut, transfer encoding, and film grain.

use enki_core::recipe::EffectsParams;

use crate::image::SRGB_TO_P3;
use crate::math::*;
use crate::tone::{Lane, N};

/// Color space of encoded output samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutputGamut {
    #[default]
    Srgb,
    DisplayP3,
}

/// Turns linear working RGB into encoded output RGB.
pub struct Finish {
    vignette: Option<Vignette>,
    grain: Option<Grain>,
    p3: bool,
}

struct Vignette {
    amount: f32,
    inner: f32,
    inv: f32,
    box_mix: f32,
    circle_mix: f32,
    protect: f32,
    aspect: [f32; 2],
    circle_norm: f32,
}

struct Grain {
    strength: f32,
    freq: [f32; 2],
    fine: f32,
}

impl Finish {
    pub fn new(fx: &EffectsParams, w: u32, h: u32, gamut: OutputGamut) -> Self {
        let long = w.max(h).max(1) as f32;
        let aspect = [w as f32 / long, h as f32 / long];
        let round = fx.vignette_roundness / 100.0;
        let base = 1280.0 / (0.65 + fx.grain_size / 100.0 * 2.75);
        Self {
            vignette: fx.has_vignette().then(|| Vignette {
                amount: fx.vignette_amount / 100.0,
                inner: fx.vignette_midpoint / 100.0 * 0.95,
                inv: 1.0 / (0.08 + fx.vignette_feather / 100.0 * 0.95),
                box_mix: (-round).max(0.0) * 0.72,
                circle_mix: round.max(0.0),
                protect: fx.vignette_highlights / 100.0,
                aspect,
                circle_norm: 1.0 / aspect[0].min(aspect[1]).max(0.25),
            }),
            grain: fx.has_grain().then(|| Grain {
                strength: fx.grain_amount / 100.0 * 0.22,
                freq: [base * aspect[0], base * aspect[1]],
                fine: fx.grain_roughness / 100.0 * 0.55,
            }),
            p3: gamut == OutputGamut::DisplayP3,
        }
    }

    /// `u` holds normalized x positions, `v` the row's normalized y.
    pub fn apply(&self, rgb: [&mut Lane; 3], u: &Lane, v: f32) {
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: AVX2 support was just checked at runtime.
            unsafe { self.apply_avx2(rgb, u, v) };
            return;
        }
        self.apply_body(rgb, u, v);
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    fn apply_avx2(&self, rgb: [&mut Lane; 3], u: &Lane, v: f32) {
        self.apply_body(rgb, u, v);
    }

    #[inline(always)]
    fn apply_body(&self, rgb: [&mut Lane; 3], u: &Lane, v: f32) {
        let [r, g, b] = rgb;
        if let Some(f) = &self.vignette {
            let dy = (v - 0.5) * 2.0;
            for i in 0..N {
                let dx = (u[i] - 0.5) * 2.0;
                let ell = (dx * dx + dy * dy).sqrt();
                let sq = fmax(dx.abs(), dy.abs());
                let (cx, cy) = (dx * f.aspect[0], dy * f.aspect[1]);
                let circ = (cx * cx + cy * cy).sqrt() * f.circle_norm;
                let d = ell + (sq - ell) * f.box_mix + (circ - ell) * f.circle_mix;
                let m = smooth01((d - f.inner) * f.inv);
                let y = fmin(fmax(luma(r[i], g[i], b[i]), 0.0), 1.5).sqrt();
                let keep = 1.0 - f.protect * smooth01((y - 0.35) * (1.0 / 0.65));
                let dark = exp2(fmin(f.amount, 0.0) * 2.6 * m * keep);
                let lift = fmax(f.amount, 0.0) * 0.80 * m;
                let k = dark * (1.0 + lift * 1.2);
                r[i] = r[i] * k + lift * 0.16;
                g[i] = g[i] * k + lift * 0.16;
                b[i] = b[i] * k + lift * 0.16;
            }
        }
        if self.p3 {
            let m = &SRGB_TO_P3;
            for i in 0..N {
                let (x, y, z) = (r[i], g[i], b[i]);
                r[i] = m[0][0] * x + m[0][1] * y;
                g[i] = m[1][0] * x + m[1][1] * y;
                b[i] = m[2][0] * x + m[2][1] * y + m[2][2] * z;
            }
        }
        let mut delta = [0.0; N];
        if let Some(f) = &self.grain {
            let gy = v * f.freq[1];
            for i in 0..N {
                let gx = u[i] * f.freq[0];
                let coarse = value_noise(gx, gy);
                let fine = value_noise(gx * 2.13 + 17.3, gy * 2.13 + 31.7);
                let n = coarse + (fine - coarse) * f.fine;
                let p = srgb_encode(luma(r[i], g[i], b[i]));
                let env = fmin(fmax((4.0 * p * (1.0 - p)).sqrt(), 0.14), 1.0);
                delta[i] = n * f.strength * env;
            }
        }
        for lane in [r, g, b] {
            for i in 0..N {
                lane[i] = sat(srgb_encode(lane[i]) + delta[i]);
            }
        }
    }
}
