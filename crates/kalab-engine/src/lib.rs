//! Pure-Rust linear-`f32` non-destructive tiled/row-parallel photo engine for Kalab.
//!
//! Covers M1 + early HSL & `.cube` 3D LUT support:
//! - Compact `u8` source storage + 2048 px linear `f32` interactive proxy + 1024 px fast-drag mip
//! - Fused Stage 5 linear `f32` kernel (Profile LUT, WB, Exposure, Contrast, Highlights/Shadows,
//!   Whites/Blacks, Oklab Vibrance/Saturation, 8-band OkLCh HSL + B&W Mix, Look LUT)
//! - Stage 2 Geometry (90° rotate, H/V flip, straighten `-45°..+45°`, normalized crop)
//! - Simultaneous 256-bin RGB histogram + shadow/highlight clipping overlay (`J`)
//! - Full-resolution multi-threaded export & 33³ `.cube` LUT baking

use std::sync::OnceLock;
use std::thread;

use kalab_core::color::{
    build_linear_to_srgb_lut, build_srgb8_to_linear_lut, grading_wheel_to_oklab_ab,
    hue_band_weight, linear_luma, linear_to_srgb, oklab_to_linear_srgb, srgb_to_linear,
    white_balance_gains,
};
use kalab_core::lut::Lut3D;
use kalab_core::recipe::{EditRecipe, EffectsParams, GeometryParams, HslChannel, LutPlacement};

static SRGB8_TO_LIN: OnceLock<[f32; 256]> = OnceLock::new();
static LIN_TO_SRGB: OnceLock<[f32; 4096]> = OnceLock::new();
static SRGB12_TO_LIN: OnceLock<[f32; 4096]> = OnceLock::new();

#[inline]
fn srgb8_lut() -> &'static [f32; 256] {
    SRGB8_TO_LIN.get_or_init(build_srgb8_to_linear_lut)
}

#[inline]
fn lin_to_srgb_lut() -> &'static [f32; 4096] {
    LIN_TO_SRGB.get_or_init(build_linear_to_srgb_lut)
}

#[inline]
fn srgb12_to_lin_lut() -> &'static [f32; 4096] {
    SRGB12_TO_LIN.get_or_init(|| {
        let mut lut = [0.0_f32; 4096];
        for (i, slot) in lut.iter_mut().enumerate() {
            *slot = srgb_to_linear(i as f32 / 4095.0);
        }
        lut
    })
}

#[inline]
fn fast_linear_to_srgb(v: f32) -> f32 {
    let lut = lin_to_srgb_lut();
    let idx = (v.clamp(0.0, 1.0) * 4095.0) as usize;
    lut[idx.min(4095)]
}

#[inline]
fn fast_srgb_to_linear(v: f32) -> f32 {
    let lut = srgb12_to_lin_lut();
    let idx = (v.clamp(0.0, 1.0) * 4095.0) as usize;
    lut[idx.min(4095)]
}

/// Fast `2^x` using IEEE-754 exponent construction + degree-4 minimax polynomial (`< 1e-5` rel err).
#[inline]
fn fast_exp2(x: f32) -> f32 {
    let xc = x.clamp(-20.0, 20.0);
    let xi = xc.floor();
    let f = xc - xi;
    let p = 1.0
        + f * (core::f32::consts::LN_2 + f * (0.240_226_5 + f * (0.055_504_1 + f * 0.011_122_2)));
    let exp_bits = ((xi as i32 + 127) as u32) << 23;
    p * f32::from_bits(exp_bits)
}

/// Fast `log2(x)` for positive `x` using IEEE-754 exponent extraction + Padé series (`< 2e-4` err).
#[inline]
fn fast_log2(x: f32) -> f32 {
    let bits = x.to_bits();
    let exp = ((bits >> 23) as i32 - 127) as f32;
    let m = f32::from_bits((bits & 0x007F_FFFF) | 0x3F80_0000);
    let t = (m - 1.0) / (m + 1.0);
    let t2 = t * t;
    exp + 2.885_390_2 * t * (1.0 + t2 * (0.333_333_34 + t2 * 0.2))
}

/// Fast cube root for `x >= 0` using IEEE-754 seed + 2 Newton-Raphson iterations (`< 1e-6` rel err).
#[inline]
fn fast_cbrt(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut y = f32::from_bits(x.to_bits() / 3 + 0x2a51_7d47);
    y = (2.0 * y + x / (y * y)) * (1.0 / 3.0);
    (2.0 * y + x / (y * y)) * (1.0 / 3.0)
}

/// Fast Oklab conversion from linear sRGB using `fast_cbrt` (zero libm calls).
#[inline]
fn fast_linear_srgb_to_oklab(rgb: [f32; 3]) -> [f32; 3] {
    let r = rgb[0].max(0.0);
    let g = rgb[1].max(0.0);
    let b = rgb[2].max(0.0);

    let l = 0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b;
    let m = 0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b;
    let s = 0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b;

    let l_ = fast_cbrt(l);
    let m_ = fast_cbrt(m);
    let s_ = fast_cbrt(s);

    [
        0.210_454_26 * l_ + 0.793_617_8 * m_ - 0.004_072_047 * s_,
        1.977_998_5 * l_ - 2.428_592_2 * m_ + 0.450_593_7 * s_,
        0.025_904_037 * l_ + 0.782_771_77 * m_ - 0.808_675_77 * s_,
    ]
}

/// Fast normalized hue angle in `[0.0, 1.0)` matching `atan2(y, x).rem_euclid(TAU) / TAU` (`< 0.05°`).
#[inline]
fn fast_hue_unit(y: f32, x: f32) -> f32 {
    let ax = x.abs();
    let ay = y.abs();
    let max_v = ax.max(ay);
    if max_v <= 1e-12 {
        return 0.0;
    }
    let a = ax.min(ay) / max_v;
    let s = a * a;
    let mut r = ((-0.046_496_474 * s + 0.159_314_22) * s - 0.327_622_77) * s * a + a;
    if ay > ax {
        r = core::f32::consts::FRAC_PI_2 - r;
    }
    if x < 0.0 {
        r = core::f32::consts::PI - r;
    }
    if y < 0.0 {
        r = core::f32::consts::TAU - r;
    }
    let u = r * (1.0 / core::f32::consts::TAU);
    if u >= 1.0 { 0.0 } else { u }
}

/// Ordered stages of Kalab's dirty-tracked processing DAG.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PipelineStage {
    OpticsAndGeometry = 0,
    Healing = 1,
    PreToneDenoise = 2,
    GlobalToneAndColor = 3,
    LocalEffects = 4,
    Masking = 5,
    DetailAndFinishing = 6,
    OutputTransform = 7,
}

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
    fn merge(&mut self, other: &Self) {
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

/// Linear `f32` RGB proxy image used for real-time 60 FPS editing.
#[derive(Debug, Clone)]
pub struct LinearBuffer {
    pub width: u32,
    pub height: u32,
    /// Packed linear sRGB triplets `[r, g, b]`.
    pub pixels: Vec<[f32; 3]>,
}

/// Rendered 8-bit sRGB RGBA frame + live histogram.
#[derive(Debug, Clone)]
pub struct RenderedFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub histogram: Histogram256,
}

/// Loaded photo with compact `u8` source + prebuilt linear `f32` interactive proxies.
#[derive(Debug, Clone)]
pub struct WorkingImage {
    pub source_width: u32,
    pub source_height: u32,
    pub source_rgba: Vec<u8>,
    pub proxy: LinearBuffer,
    pub fast_proxy: Option<LinearBuffer>,
}

impl WorkingImage {
    pub const PROXY_MAX_EDGE: u32 = 1600;
    pub const FAST_PROXY_MAX_EDGE: u32 = 960;

    /// Builds a `WorkingImage` from decoded RGBA8 source pixels.
    pub fn from_rgba8(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        let proxy = build_linear_proxy(&rgba, width, height, Self::PROXY_MAX_EDGE);
        let fast_proxy = if proxy.width.max(proxy.height) > Self::FAST_PROXY_MAX_EDGE {
            Some(downsample_linear(&proxy, Self::FAST_PROXY_MAX_EDGE))
        } else {
            None
        };
        Self {
            source_width: width,
            source_height: height,
            source_rgba: rgba,
            proxy,
            fast_proxy,
        }
    }

    /// Approximate working memory footprint in bytes (source + proxies).
    pub fn memory_bytes(&self) -> usize {
        self.source_rgba.len()
            + self.proxy.pixels.len() * std::mem::size_of::<[f32; 3]>()
            + self
                .fast_proxy
                .as_ref()
                .map_or(0, |f| f.pixels.len() * std::mem::size_of::<[f32; 3]>())
    }
}

/// Options controlling interactive preview vs full export rendering.
#[derive(Debug, Clone, Copy, Default)]
pub struct RenderFlags {
    /// Use the smaller fast-drag proxy during continuous pointer drag.
    pub fast_drag: bool,
    /// Overlay blue (shadow clip) and red (highlight clip) pixels (`J`).
    pub show_clipping: bool,
    /// Skip applying crop rectangle (e.g. while user is actively dragging the crop frame).
    pub ignore_crop: bool,
    /// Render neutral unedited source (Before comparison `\`).
    pub bypass_edits: bool,
}

#[derive(Clone, Copy)]
struct PreparedGrading {
    active: bool,
    sh_a: f32,
    sh_b: f32,
    sh_l: f32,
    mid_a: f32,
    mid_b: f32,
    mid_l: f32,
    hi_a: f32,
    hi_b: f32,
    hi_l: f32,
    gl_a: f32,
    gl_b: f32,
    gl_l: f32,
    pivot: f32,
    spread: f32,
}

impl PreparedGrading {
    fn new(recipe: &EditRecipe) -> Self {
        let g = &recipe.grading;
        if g.is_identity() {
            return Self {
                active: false,
                sh_a: 0.0,
                sh_b: 0.0,
                sh_l: 0.0,
                mid_a: 0.0,
                mid_b: 0.0,
                mid_l: 0.0,
                hi_a: 0.0,
                hi_b: 0.0,
                hi_l: 0.0,
                gl_a: 0.0,
                gl_b: 0.0,
                gl_l: 0.0,
                pivot: 0.5,
                spread: 0.33,
            };
        }
        let [sh_a, sh_b] = grading_wheel_to_oklab_ab(g.shadows.hue, g.shadows.sat);
        let [mid_a, mid_b] = grading_wheel_to_oklab_ab(g.midtones.hue, g.midtones.sat);
        let [hi_a, hi_b] = grading_wheel_to_oklab_ab(g.highlights.hue, g.highlights.sat);
        let [gl_a, gl_b] = grading_wheel_to_oklab_ab(g.global.hue, g.global.sat);
        let balance = (g.balance / 100.0).clamp(-1.0, 1.0);
        let blending = (g.blending / 100.0).clamp(0.0, 1.0);
        Self {
            active: true,
            sh_a,
            sh_b,
            sh_l: (g.shadows.lum / 100.0) * 0.20,
            mid_a,
            mid_b,
            mid_l: (g.midtones.lum / 100.0) * 0.20,
            hi_a,
            hi_b,
            hi_l: (g.highlights.lum / 100.0) * 0.20,
            gl_a,
            gl_b,
            gl_l: (g.global.lum / 100.0) * 0.18,
            pivot: 0.50 - balance * 0.20,
            spread: 0.16 + blending * 0.34,
        }
    }
}

#[derive(Clone, Copy)]
struct PreparedEffects {
    active: bool,
    has_vignette: bool,
    has_grain: bool,
    vig_amount: f32,
    vig_inner: f32,
    vig_inv_feather: f32,
    vig_roundness: f32,
    vig_highlights: f32,
    aspect_x: f32,
    aspect_y: f32,
    grain_strength: f32,
    grain_freq_x: f32,
    grain_freq_y: f32,
    grain_roughness: f32,
}

impl PreparedEffects {
    fn new(fx: &EffectsParams, out_w: u32, out_h: u32) -> Self {
        let has_vignette = fx.has_vignette();
        let has_grain = fx.has_grain();
        let w = out_w.max(1) as f32;
        let h = out_h.max(1) as f32;
        let long = w.max(h);
        let aspect_x = w / long;
        let aspect_y = h / long;

        let inner = (fx.vignette_midpoint / 100.0).clamp(0.0, 1.0) * 0.95;
        let fw = 0.08 + (fx.vignette_feather / 100.0).clamp(0.0, 1.0) * 0.95;

        // Resolution-independent grain grid frequency across the long edge so preview matches export.
        let base_freq = 1280.0 / (0.65 + (fx.grain_size / 100.0).clamp(0.0, 1.0) * 2.75);
        Self {
            active: has_vignette || has_grain,
            has_vignette,
            has_grain,
            vig_amount: (fx.vignette_amount / 100.0).clamp(-1.0, 1.0),
            vig_inner: inner,
            vig_inv_feather: 1.0 / fw,
            vig_roundness: (fx.vignette_roundness / 100.0).clamp(-1.0, 1.0),
            vig_highlights: (fx.vignette_highlights / 100.0).clamp(0.0, 1.0),
            aspect_x,
            aspect_y,
            grain_strength: (fx.grain_amount / 100.0).clamp(0.0, 1.0) * 0.22,
            grain_freq_x: base_freq * aspect_x,
            grain_freq_y: base_freq * aspect_y,
            grain_roughness: (fx.grain_roughness / 100.0).clamp(0.0, 1.0),
        }
    }

    #[inline]
    fn apply(&self, mut rgb: [f32; 3], u: f32, v: f32) -> [f32; 3] {
        if self.has_vignette {
            let dx = (u - 0.5) * 2.0;
            let dy = (v - 0.5) * 2.0;
            let dist = if self.vig_roundness < 0.0 {
                let r_ell = (dx * dx + dy * dy).sqrt();
                let r_box = dx.abs().max(dy.abs());
                let k = -self.vig_roundness;
                r_ell + (r_box - r_ell) * (k * 0.72)
            } else if self.vig_roundness > 0.0 {
                let r_ell = (dx * dx + dy * dy).sqrt();
                let cdx = dx * self.aspect_x;
                let cdy = dy * self.aspect_y;
                let r_circ =
                    (cdx * cdx + cdy * cdy).sqrt() / self.aspect_x.min(self.aspect_y).max(0.25);
                r_ell + (r_circ - r_ell) * self.vig_roundness
            } else {
                (dx * dx + dy * dy).sqrt()
            };

            let t = ((dist - self.vig_inner) * self.vig_inv_feather).clamp(0.0, 1.0);
            let mask = t * t * (3.0 - 2.0 * t);
            if mask > 1e-5 {
                if self.vig_amount < 0.0 {
                    let hl_prot = if self.vig_highlights > 1e-4 {
                        let y = linear_luma(rgb).clamp(0.0, 1.5).sqrt();
                        let ht = ((y - 0.35) * (1.0 / 0.65)).clamp(0.0, 1.0);
                        1.0 - self.vig_highlights * (ht * ht * (3.0 - 2.0 * ht))
                    } else {
                        1.0
                    };
                    let mult = fast_exp2(self.vig_amount * 2.6 * mask * hl_prot);
                    rgb[0] *= mult;
                    rgb[1] *= mult;
                    rgb[2] *= mult;
                } else {
                    let lift = self.vig_amount * 0.80 * mask;
                    rgb[0] = rgb[0] * (1.0 + lift * 1.2) + lift * 0.16;
                    rgb[1] = rgb[1] * (1.0 + lift * 1.2) + lift * 0.16;
                    rgb[2] = rgb[2] * (1.0 + lift * 1.2) + lift * 0.16;
                }
            }
        }

        if self.has_grain {
            let gx = u * self.grain_freq_x;
            let gy = v * self.grain_freq_y;
            let coarse = value_noise_2d(gx, gy);
            let n = if self.grain_roughness > 0.02 {
                let fine = value_noise_2d(gx * 2.13 + 17.3, gy * 2.13 + 31.7);
                coarse * (1.0 - self.grain_roughness * 0.55) + fine * (self.grain_roughness * 0.55)
            } else {
                coarse
            };
            // Convert linear pixel luma to perceptual space for natural silver-halide midtone weighting.
            let y = linear_luma(rgb).clamp(0.0, 1.0);
            let p = fast_linear_to_srgb(y);
            let env = (4.0 * p * (1.0 - p)).sqrt().clamp(0.14, 1.0);
            let delta = n * self.grain_strength * env;
            // Apply in perceptual sRGB space so grain feels uniform across tones.
            rgb[0] = fast_srgb_to_linear((fast_linear_to_srgb(rgb[0]) + delta).clamp(0.0, 1.0));
            rgb[1] = fast_srgb_to_linear((fast_linear_to_srgb(rgb[1]) + delta).clamp(0.0, 1.0));
            rgb[2] = fast_srgb_to_linear((fast_linear_to_srgb(rgb[2]) + delta).clamp(0.0, 1.0));
        }

        rgb
    }
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let denom = edge1 - edge0;
    if denom.abs() < 1e-6 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn hash2_signed(ix: i32, iy: i32) -> f32 {
    let mut n = (ix as u32)
        .wrapping_mul(374_761_393)
        .wrapping_add((iy as u32).wrapping_mul(668_265_263));
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    n ^= n >> 16;
    // Map to [-1.0, 1.0].
    ((n & 0x00FF_FFFF) as f32) * (2.0 / 16_777_215.0) - 1.0
}

#[inline]
fn value_noise_2d(x: f32, y: f32) -> f32 {
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let sx = fx * fx * (3.0 - 2.0 * fx);
    let sy = fy * fy * (3.0 - 2.0 * fy);
    let n00 = hash2_signed(x0, y0);
    let n10 = hash2_signed(x0 + 1, y0);
    let n01 = hash2_signed(x0, y0 + 1);
    let n11 = hash2_signed(x0 + 1, y0 + 1);
    let nx0 = n00 + (n10 - n00) * sx;
    let nx1 = n01 + (n11 - n01) * sx;
    nx0 + (nx1 - nx0) * sy
}

#[inline]
fn sample_curve_lut(lut: &[f32; 1024], x: f32) -> f32 {
    let f = x.clamp(0.0, 1.0) * 1023.0;
    let idx = (f as usize).min(1022);
    let frac = f - idx as f32;
    lut[idx] + (lut[idx + 1] - lut[idx]) * frac
}

/// Precomputed per-frame Stage 5 constants so the inner pixel loop stays branch-minimal.
struct PreparedStage5<'a> {
    wb_gains: [f32; 3],
    has_wb: bool,
    exp_gain: f32,
    has_exp: bool,
    contrast_power: f32,
    has_contrast: bool,
    highlights: f32,
    shadows: f32,
    whites: f32,
    blacks: f32,
    has_tonal_regions: bool,
    curve_luts: Option<[[f32; 1024]; 3]>,
    vibrance: f32,
    saturation: f32,
    has_oklab_color: bool,
    hsl_active: bool,
    bw_mix: bool,
    grading: PreparedGrading,
    /// Precomputed 256-bin hue table: `[d_hue_rad, cos_full, sin_full, sat_mult, d_lum]`.
    hsl_hue_lut: [[f32; 5]; 256],
    /// Precomputed 256-bin skin-tone protection factor for Vibrance.
    skin_prot_lut: [f32; 256],
    lut: Option<&'a Lut3D>,
    lut_placement: LutPlacement,
    lut_strength: f32,
}

impl<'a> PreparedStage5<'a> {
    fn new(recipe: &EditRecipe, lut: Option<&'a Lut3D>) -> Self {
        let wb_gains = white_balance_gains(recipe.color.temp, recipe.color.tint);
        let has_wb = recipe.color.temp.abs() > 1e-4 || recipe.color.tint.abs() > 1e-4;
        let has_exp = recipe.light.exposure.abs() > 1e-4;
        let exp_gain = if has_exp {
            2.0_f32.powf(recipe.light.exposure)
        } else {
            1.0
        };
        let has_contrast = recipe.light.contrast.abs() > 1e-4;
        let contrast_power = 1.0 + (recipe.light.contrast / 100.0) * 0.72;

        let highlights = recipe.light.highlights / 100.0;
        let shadows = recipe.light.shadows / 100.0;
        let whites = recipe.light.whites / 100.0;
        let blacks = recipe.light.blacks / 100.0;
        let has_tonal_regions = highlights.abs() > 1e-4
            || shadows.abs() > 1e-4
            || whites.abs() > 1e-4
            || blacks.abs() > 1e-4;

        let curve_luts = if recipe.curves.is_identity() {
            None
        } else {
            Some(recipe.curves.bake_rgb_luts())
        };

        let vibrance = recipe.color.vibrance / 100.0;
        let saturation = recipe.color.saturation / 100.0;
        let hsl_active = !recipe.hsl.is_identity();
        let grading = PreparedGrading::new(recipe);
        let has_oklab_color =
            vibrance.abs() > 1e-4 || saturation.abs() > 1e-4 || hsl_active || grading.active;

        let mut hsl_hue_lut = [[0.0_f32, 1.0, 0.0, 1.0, 0.0]; 256];
        if hsl_active {
            let mut hsl_bands = [[0.0_f32; 3]; 8];
            for (i, b) in recipe.hsl.bands.iter().enumerate() {
                hsl_bands[i] = [b.hue / 100.0, b.saturation / 100.0, b.luminance / 100.0];
            }
            for (bin, entry) in hsl_hue_lut.iter_mut().enumerate() {
                let hue = (bin as f32) * (360.0 / 256.0);
                let mut d_hue = 0.0_f32;
                let mut d_sat = 0.0_f32;
                let mut d_lum = 0.0_f32;
                let mut w_sum = 0.0_f32;
                for ch in HslChannel::ALL {
                    let b = hsl_bands[ch.index()];
                    if b[0] == 0.0 && b[1] == 0.0 && b[2] == 0.0 {
                        continue;
                    }
                    let w = hue_band_weight(hue, ch.oklch_hue_deg(), 46.0);
                    if w > 0.0 {
                        d_hue += b[0] * w;
                        d_sat += b[1] * w;
                        d_lum += b[2] * w;
                        w_sum += w;
                    }
                }
                if w_sum > 1e-5 {
                    let norm = w_sum.max(1.0);
                    let dh_rad = ((d_hue / norm) * 32.0).to_radians();
                    let (sin_dh, cos_dh) = dh_rad.sin_cos();
                    let sat_mult = (1.0 + (d_sat / norm)).max(0.0);
                    let dl = (d_lum / norm) * 0.20;
                    *entry = [dh_rad, cos_dh, sin_dh, sat_mult, dl];
                }
            }
        }

        let mut skin_prot_lut = [1.0_f32; 256];
        if vibrance.abs() > 1e-4 {
            for (bin, slot) in skin_prot_lut.iter_mut().enumerate() {
                let hue = (bin as f32) * (360.0 / 256.0);
                *slot = 1.0 - 0.55 * hue_band_weight(hue, 50.0, 28.0);
            }
        }

        let lut_strength = (recipe.lut.intensity / 100.0).clamp(0.0, 2.0);
        let active_lut = if lut_strength > 1e-4 { lut } else { None };

        Self {
            wb_gains,
            has_wb,
            exp_gain,
            has_exp,
            contrast_power,
            has_contrast,
            highlights,
            shadows,
            whites,
            blacks,
            has_tonal_regions,
            curve_luts,
            vibrance,
            saturation,
            has_oklab_color,
            hsl_active,
            bw_mix: recipe.hsl.bw_mix,
            grading,
            hsl_hue_lut,
            skin_prot_lut,
            lut: active_lut,
            lut_placement: recipe.lut.placement,
            lut_strength,
        }
    }

    #[inline]
    fn apply_lut_linear(&self, rgb: [f32; 3], lut: &Lut3D) -> [f32; 3] {
        let srgb = [
            fast_linear_to_srgb(rgb[0]),
            fast_linear_to_srgb(rgb[1]),
            fast_linear_to_srgb(rgb[2]),
        ];
        let graded = lut.sample_tetrahedral(srgb);
        let t = self.lut_strength;
        let blended = [
            (srgb[0] + (graded[0] - srgb[0]) * t).clamp(0.0, 1.0),
            (srgb[1] + (graded[1] - srgb[1]) * t).clamp(0.0, 1.0),
            (srgb[2] + (graded[2] - srgb[2]) * t).clamp(0.0, 1.0),
        ];
        [
            fast_srgb_to_linear(blended[0]),
            fast_srgb_to_linear(blended[1]),
            fast_srgb_to_linear(blended[2]),
        ]
    }

    #[inline]
    fn eval_linear(&self, mut rgb: [f32; 3]) -> [f32; 3] {
        // 0. Profile LUT (pre-grade, Lightroom Profile style).
        if let Some(lut) = self.lut
            && self.lut_placement == LutPlacement::Profile
        {
            rgb = self.apply_lut_linear(rgb, lut);
        }

        // 1. White Balance (luminance-normalized linear gains).
        if self.has_wb {
            rgb[0] *= self.wb_gains[0];
            rgb[1] *= self.wb_gains[1];
            rgb[2] *= self.wb_gains[2];
        }

        // 2. Exposure (linear 2^EV gain).
        if self.has_exp {
            rgb[0] *= self.exp_gain;
            rgb[1] *= self.exp_gain;
            rgb[2] *= self.exp_gain;
        }

        // 3. Contrast (0.18-pivot power curve in linear light).
        if self.has_contrast {
            const PIVOT: f32 = 0.18;
            const INV_PIVOT: f32 = 1.0 / 0.18;
            for c in &mut rgb {
                let v = *c;
                *c = if v > 1e-6 {
                    PIVOT * fast_exp2(self.contrast_power * fast_log2(v * INV_PIVOT))
                } else {
                    0.0
                };
            }
        }

        // 4. Highlights / Shadows / Whites / Blacks (hue-preserving luminance gain).
        if self.has_tonal_regions {
            let y = linear_luma(rgb).max(0.0);
            let p = y.clamp(0.0, 1.5).sqrt().min(1.2);
            let mut ev_shift = 0.0_f32;

            if self.shadows != 0.0 {
                let t = 1.0 - (p * (1.0 / 0.60)).clamp(0.0, 1.0);
                ev_shift += self.shadows * 1.45 * t * t;
            }
            if self.highlights != 0.0 {
                let t = ((p - 0.35) * (1.0 / 0.65)).clamp(0.0, 1.0);
                ev_shift += self.highlights * 1.25 * t * t;
            }
            if self.whites != 0.0 {
                let t = ((p - 0.62) * (1.0 / 0.38)).clamp(0.0, 1.0);
                ev_shift += self.whites * 1.10 * t * t;
            }

            if ev_shift != 0.0 {
                let mult = fast_exp2(ev_shift);
                rgb[0] *= mult;
                rgb[1] *= mult;
                rgb[2] *= mult;
            }

            if self.blacks != 0.0 {
                let t = 1.0 - (p * (1.0 / 0.36)).clamp(0.0, 1.0);
                let lift = self.blacks * 0.045 * t * t;
                rgb[0] = (rgb[0] + lift).max(0.0);
                rgb[1] = (rgb[1] + lift).max(0.0);
                rgb[2] = (rgb[2] + lift).max(0.0);
            }
        }

        // 4b. Tone Curves (Parametric + Master + R/G/B Fritsch-Carlson monotone splines).
        if let Some(ref luts) = self.curve_luts {
            for (c, lut) in luts.iter().enumerate() {
                let s = fast_linear_to_srgb(rgb[c]);
                let mapped = sample_curve_lut(lut, s);
                rgb[c] = fast_srgb_to_linear(mapped);
            }
        }

        // 5. Oklab Vibrance, Saturation, 8-Band OkLCh HSL Color Mixer & 3-Way Color Grading.
        if self.has_oklab_color {
            let clamped = [rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0)];
            let mut lab = fast_linear_srgb_to_oklab(clamped);
            let c = (lab[1] * lab[1] + lab[2] * lab[2]).sqrt();

            let hue_bin = if (self.hsl_active || self.vibrance != 0.0) && c > 1e-6 {
                (fast_hue_unit(lab[2], lab[1]) * 256.0) as usize & 255
            } else {
                0
            };

            if self.hsl_active {
                let chroma_gate = (c * (1.0 / 0.035)).clamp(0.0, 1.0);
                if chroma_gate > 0.0 {
                    let [dh_rad, cos_full, sin_full, sat_mult, d_lum] = self.hsl_hue_lut[hue_bin];
                    if dh_rad != 0.0 {
                        let (cos_r, sin_r) = if chroma_gate >= 1.0 {
                            (cos_full, sin_full)
                        } else {
                            let (s, c_v) = (dh_rad * chroma_gate).sin_cos();
                            (c_v, s)
                        };
                        let a = lab[1];
                        let b = lab[2];
                        lab[1] = a * cos_r - b * sin_r;
                        lab[2] = a * sin_r + b * cos_r;
                    }
                    if sat_mult != 1.0 {
                        let clamped_mult = if c * sat_mult > 0.45 {
                            0.45 / c.max(1e-5)
                        } else {
                            sat_mult
                        };
                        lab[1] *= clamped_mult;
                        lab[2] *= clamped_mult;
                    }
                    if d_lum != 0.0 {
                        lab[0] = (lab[0] + d_lum * chroma_gate).clamp(0.0, 1.15);
                    }
                }
                if self.bw_mix {
                    lab[1] = 0.0;
                    lab[2] = 0.0;
                }
            }

            if !self.bw_mix && (self.vibrance != 0.0 || self.saturation != 0.0) {
                let mut scale = (1.0 + self.saturation).max(0.0);
                if self.vibrance != 0.0 {
                    let skin_prot = self.skin_prot_lut[hue_bin];
                    let low_sat_weight = (1.0 - (c * (1.0 / 0.22)).clamp(0.0, 1.0)).max(0.15);
                    scale *= (1.0 + self.vibrance * 0.85 * low_sat_weight * skin_prot).max(0.0);
                }
                lab[1] *= scale;
                lab[2] *= scale;
            }

            // 5b. 3-Way + Global Color Grading (Shadows / Midtones / Highlights / Global).
            if self.grading.active {
                let g = &self.grading;
                let l = lab[0].clamp(0.0, 1.0);
                let lo = (g.pivot - g.spread).max(0.0);
                let hi = (g.pivot + g.spread).min(1.0);
                let w_sh = 1.0 - smoothstep(lo, (g.pivot + g.spread * 0.40).min(0.98), l);
                let w_hi = smoothstep((g.pivot - g.spread * 0.40).max(0.02), hi, l);
                let mid_dist = ((l - g.pivot) / (g.spread * 1.15).max(0.15)).abs();
                let w_mid = (1.0 - mid_dist).clamp(0.0, 1.0);
                let w_mid = w_mid * w_mid * (3.0 - 2.0 * w_mid);

                // Gently protect pure black and clipped white endpoints from flat color fog.
                let tint_env = ((l * 7.5).min(1.0) * ((1.0 - l) * 5.0).min(1.0)).max(0.12);
                let lum_env = (4.0 * l * (1.0 - l)).clamp(0.05, 1.0);

                lab[1] += (w_sh * g.sh_a + w_mid * g.mid_a + w_hi * g.hi_a + g.gl_a) * tint_env;
                lab[2] += (w_sh * g.sh_b + w_mid * g.mid_b + w_hi * g.hi_b + g.gl_b) * tint_env;
                lab[0] = (lab[0]
                    + (w_sh * g.sh_l + w_mid * g.mid_l + w_hi * g.hi_l + g.gl_l) * lum_env)
                    .clamp(0.0, 1.15);
            }

            rgb = oklab_to_linear_srgb(lab);
        }

        // 6. Look LUT (post-grade finishing LUT).
        if let Some(lut) = self.lut
            && self.lut_placement == LutPlacement::Look
        {
            rgb = self.apply_lut_linear(rgb, lut);
        }

        rgb
    }
}

/// Evaluates Stage 5 (Global Tone, Curves, Color, HSL & 3-Way Grading) for a single linear RGB pixel.
#[inline]
pub fn eval_global_tone_color_linear(rgb: [f32; 3], recipe: &EditRecipe) -> [f32; 3] {
    PreparedStage5::new(recipe, None).eval_linear(rgb)
}

/// Converts an 8-bit sRGB pixel through Stage 5 and back to sRGB u8.
pub fn eval_pixel_srgb8(rgb: [u8; 3], recipe: &EditRecipe) -> [u8; 3] {
    let lut = srgb8_lut();
    let lin = [
        lut[rgb[0] as usize],
        lut[rgb[1] as usize],
        lut[rgb[2] as usize],
    ];
    let out = eval_global_tone_color_linear(lin, recipe);
    [
        (linear_to_srgb(out[0]) * 255.0).round().clamp(0.0, 255.0) as u8,
        (linear_to_srgb(out[1]) * 255.0).round().clamp(0.0, 255.0) as u8,
        (linear_to_srgb(out[2]) * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

/// Renders an interactive preview frame from `WorkingImage`'s linear proxy in parallel.
pub fn render_preview(
    image: &WorkingImage,
    recipe: &EditRecipe,
    active_lut: Option<&Lut3D>,
    flags: RenderFlags,
) -> RenderedFrame {
    let src = if flags.fast_drag {
        image.fast_proxy.as_ref().unwrap_or(&image.proxy)
    } else {
        &image.proxy
    };

    let mut geom = recipe.geometry;
    if flags.ignore_crop {
        geom.crop = kalab_core::recipe::CropRect::default();
    }

    let (out_w, out_h) = geometry_output_dims(src.width, src.height, &geom);
    let (prepared, effects) = if flags.bypass_edits {
        let id = EditRecipe::default();
        (
            PreparedStage5::new(&id, None),
            PreparedEffects::new(&id.effects, out_w, out_h),
        )
    } else {
        (
            PreparedStage5::new(recipe, active_lut),
            PreparedEffects::new(&recipe.effects, out_w, out_h),
        )
    };

    render_linear_with_geometry(
        src,
        out_w,
        out_h,
        &geom,
        &prepared,
        &effects,
        flags.show_clipping,
    )
}

/// Renders a full-resolution (or optionally resized) export directly from `WorkingImage`'s
/// compact `u8` source in parallel row bands without allocating a full-res `f32` buffer.
pub fn render_export(
    image: &WorkingImage,
    recipe: &EditRecipe,
    active_lut: Option<&Lut3D>,
    max_long_edge: Option<u32>,
) -> RenderedFrame {
    let geom = recipe.geometry;
    let (nat_w, nat_h) = geometry_output_dims(image.source_width, image.source_height, &geom);
    let (out_w, out_h) = match max_long_edge {
        Some(limit) if limit > 0 && nat_w.max(nat_h) > limit => {
            let scale = limit as f32 / nat_w.max(nat_h) as f32;
            (
                ((nat_w as f32 * scale).round() as u32).max(1),
                ((nat_h as f32 * scale).round() as u32).max(1),
            )
        }
        _ => (nat_w, nat_h),
    };

    let prepared = PreparedStage5::new(recipe, active_lut);
    let effects = PreparedEffects::new(&recipe.effects, out_w, out_h);
    let srgb_lut = srgb8_lut();
    let num_threads = worker_count(out_h);
    let mut out_rgba = vec![0u8; (out_w as usize) * (out_h as usize) * 4];
    let rows_per_chunk = (out_h as usize).div_ceil(num_threads);

    let geom_identity =
        geom.is_identity() && out_w == image.source_width && out_h == image.source_height;
    let mapper = GeometryMapper::new(image.source_width, image.source_height, out_w, out_h, &geom);
    let inv_w = 1.0 / out_w.max(1) as f32;
    let inv_h = 1.0 / out_h.max(1) as f32;

    let histograms: Vec<Histogram256> = thread::scope(|s| {
        let mut handles = Vec::with_capacity(num_threads);
        for (chunk_idx, chunk) in out_rgba
            .chunks_mut(rows_per_chunk * (out_w as usize) * 4)
            .enumerate()
        {
            let y_start = chunk_idx * rows_per_chunk;
            let row_count = chunk.len() / ((out_w as usize) * 4);
            let src_rgba = &image.source_rgba;
            let sw = image.source_width;
            let sh = image.source_height;
            let prep = &prepared;
            let fx = &effects;

            handles.push(s.spawn(move || {
                let mut hist = Histogram256::default();
                for local_y in 0..row_count {
                    let y = y_start + local_y;
                    let v = (y as f32 + 0.5) * inv_h;
                    let row_out = &mut chunk
                        [local_y * (out_w as usize) * 4..(local_y + 1) * (out_w as usize) * 4];
                    for x in 0..(out_w as usize) {
                        let lin = if geom_identity {
                            let idx = (y * (sw as usize) + x) * 4;
                            [
                                srgb_lut[src_rgba[idx] as usize],
                                srgb_lut[src_rgba[idx + 1] as usize],
                                srgb_lut[src_rgba[idx + 2] as usize],
                            ]
                        } else {
                            let (sx, sy) = mapper.map(x as f32, y as f32);
                            sample_rgba8_bilinear_linear(src_rgba, sw, sh, sx, sy, srgb_lut)
                        };
                        let mut graded = prep.eval_linear(lin);
                        if fx.active {
                            graded = fx.apply(graded, (x as f32 + 0.5) * inv_w, v);
                        }
                        let px = finish_pixel(graded, false, &mut hist);
                        let o = x * 4;
                        row_out[o..o + 4].copy_from_slice(&px);
                    }
                }
                hist
            }));
        }
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_default())
            .collect()
    });

    let mut total_hist = Histogram256::default();
    for h in &histograms {
        total_hist.merge(h);
    }

    RenderedFrame {
        width: out_w,
        height: out_h,
        rgba: out_rgba,
        histogram: total_hist,
    }
}

/// Bakes Kalab's current color/tone/curves/HSL/grading/LUT pipeline into a standard `.cube` 3D LUT (e.g. size 33).
pub fn bake_cube_lut(
    title: impl Into<String>,
    size: usize,
    recipe: &EditRecipe,
    active_lut: Option<&Lut3D>,
) -> Lut3D {
    let prepared = PreparedStage5::new(recipe, active_lut);
    Lut3D::from_fn(title, size, |[r, g, b]| {
        let lin = [srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b)];
        let out = prepared.eval_linear(lin);
        [
            linear_to_srgb(out[0]),
            linear_to_srgb(out[1]),
            linear_to_srgb(out[2]),
        ]
    })
}

fn render_linear_with_geometry(
    src: &LinearBuffer,
    out_w: u32,
    out_h: u32,
    geom: &GeometryParams,
    prepared: &PreparedStage5<'_>,
    effects: &PreparedEffects,
    show_clipping: bool,
) -> RenderedFrame {
    let num_threads = worker_count(out_h);
    let mut out_rgba = vec![0u8; (out_w as usize) * (out_h as usize) * 4];
    let rows_per_chunk = (out_h as usize).div_ceil(num_threads);
    let geom_identity = geom.is_identity() && out_w == src.width && out_h == src.height;
    let mapper = GeometryMapper::new(src.width, src.height, out_w, out_h, geom);
    let inv_w = 1.0 / out_w.max(1) as f32;
    let inv_h = 1.0 / out_h.max(1) as f32;

    let histograms: Vec<Histogram256> = thread::scope(|s| {
        let mut handles = Vec::with_capacity(num_threads);
        for (chunk_idx, chunk) in out_rgba
            .chunks_mut(rows_per_chunk * (out_w as usize) * 4)
            .enumerate()
        {
            let y_start = chunk_idx * rows_per_chunk;
            let row_count = chunk.len() / ((out_w as usize) * 4);
            handles.push(s.spawn(move || {
                let mut hist = Histogram256::default();
                for local_y in 0..row_count {
                    let y = y_start + local_y;
                    let v = (y as f32 + 0.5) * inv_h;
                    let row_out = &mut chunk
                        [local_y * (out_w as usize) * 4..(local_y + 1) * (out_w as usize) * 4];
                    if geom_identity {
                        let row_src =
                            &src.pixels[y * (src.width as usize)..(y + 1) * (src.width as usize)];
                        if effects.active {
                            for (x, &lin) in row_src.iter().enumerate() {
                                let graded = effects.apply(
                                    prepared.eval_linear(lin),
                                    (x as f32 + 0.5) * inv_w,
                                    v,
                                );
                                let px = finish_pixel(graded, show_clipping, &mut hist);
                                let o = x * 4;
                                row_out[o..o + 4].copy_from_slice(&px);
                            }
                        } else {
                            for (x, &lin) in row_src.iter().enumerate() {
                                let graded = prepared.eval_linear(lin);
                                let px = finish_pixel(graded, show_clipping, &mut hist);
                                let o = x * 4;
                                row_out[o..o + 4].copy_from_slice(&px);
                            }
                        }
                    } else {
                        for x in 0..(out_w as usize) {
                            let (sx, sy) = mapper.map(x as f32, y as f32);
                            let lin = sample_linear_bilinear(src, sx, sy);
                            let mut graded = prepared.eval_linear(lin);
                            if effects.active {
                                graded = effects.apply(graded, (x as f32 + 0.5) * inv_w, v);
                            }
                            let px = finish_pixel(graded, show_clipping, &mut hist);
                            let o = x * 4;
                            row_out[o..o + 4].copy_from_slice(&px);
                        }
                    }
                }
                hist
            }));
        }
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_default())
            .collect()
    });

    let mut total_hist = Histogram256::default();
    for h in &histograms {
        total_hist.merge(h);
    }

    RenderedFrame {
        width: out_w,
        height: out_h,
        rgba: out_rgba,
        histogram: total_hist,
    }
}

#[inline]
fn finish_pixel(graded: [f32; 3], show_clipping: bool, hist: &mut Histogram256) -> [u8; 4] {
    let r = (fast_linear_to_srgb(graded[0]) * 255.0 + 0.5) as u8;
    let g = (fast_linear_to_srgb(graded[1]) * 255.0 + 0.5) as u8;
    let b = (fast_linear_to_srgb(graded[2]) * 255.0 + 0.5) as u8;

    hist.r[r as usize] += 1;
    hist.g[g as usize] += 1;
    hist.b[b as usize] += 1;

    let is_shadow_clip = r <= 1 && g <= 1 && b <= 1;
    let is_high_clip = r >= 254 && g >= 254 && b >= 254;
    if is_shadow_clip {
        hist.shadow_clipped += 1;
        if show_clipping {
            return [0x3B, 0x82, 0xF6, 255];
        }
    } else if is_high_clip {
        hist.highlight_clipped += 1;
        if show_clipping {
            return [0xE8, 0x26, 0x2D, 255];
        }
    }

    [r, g, b, 255]
}

fn worker_count(rows: u32) -> usize {
    let avail = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(16);
    if rows < 64 { 1 } else { avail }
}

/// Computes cropped + rotated output pixel dimensions.
pub fn geometry_output_dims(src_w: u32, src_h: u32, geom: &GeometryParams) -> (u32, u32) {
    let (rot_w, rot_h) = if geom.rotate_90 % 2 == 1 {
        (src_h, src_w)
    } else {
        (src_w, src_h)
    };
    let crop = geom.crop.clamped();
    let w = ((rot_w as f32 * crop.w).round() as u32).max(1);
    let h = ((rot_h as f32 * crop.h).round() as u32).max(1);
    (w, h)
}

#[derive(Clone, Copy)]
struct GeometryMapper {
    src_w: f32,
    src_h: f32,
    out_w: f32,
    out_h: f32,
    crop_x: f32,
    crop_y: f32,
    crop_w: f32,
    crop_h: f32,
    rotate_90: u8,
    flip_h: bool,
    flip_v: bool,
    cos_a: f32,
    sin_a: f32,
    auto_scale: f32,
}

impl GeometryMapper {
    fn new(src_w: u32, src_h: u32, out_w: u32, out_h: u32, geom: &GeometryParams) -> Self {
        let crop = geom.crop.clamped();
        let rad = (-geom.straighten_deg).to_radians();
        let cos_a = rad.cos();
        let sin_a = rad.sin();
        // Auto-zoom inside the straighten rotation so corners never show black wedges.
        let (rot_w, rot_h) = if geom.rotate_90 % 2 == 1 {
            (src_h as f32, src_w as f32)
        } else {
            (src_w as f32, src_h as f32)
        };
        let auto_scale = if geom.straighten_deg.abs() > 1e-4 {
            let a = rad.abs();
            let s = a.sin();
            let c = a.cos();
            let sx = c + s * (rot_h / rot_w.max(1.0));
            let sy = c + s * (rot_w / rot_h.max(1.0));
            1.0 / sx.max(sy).max(1.0)
        } else {
            1.0
        };

        Self {
            src_w: src_w as f32,
            src_h: src_h as f32,
            out_w: out_w.max(1) as f32,
            out_h: out_h.max(1) as f32,
            crop_x: crop.x,
            crop_y: crop.y,
            crop_w: crop.w,
            crop_h: crop.h,
            rotate_90: geom.rotate_90 % 4,
            flip_h: geom.flip_h,
            flip_v: geom.flip_v,
            cos_a,
            sin_a,
            auto_scale,
        }
    }

    #[inline]
    fn map(&self, ox: f32, oy: f32) -> (f32, f32) {
        // 1. Output pixel -> normalized rotated/cropped coordinate in `[0, 1]`.
        let mut u = self.crop_x + ((ox + 0.5) / self.out_w) * self.crop_w;
        let mut v = self.crop_y + ((oy + 0.5) / self.out_h) * self.crop_h;

        // 2. Straighten rotation around center (0.5, 0.5).
        if self.sin_a.abs() > 1e-6 {
            let (rw, rh) = if self.rotate_90 % 2 == 1 {
                (self.src_h, self.src_w)
            } else {
                (self.src_w, self.src_h)
            };
            let dx = (u - 0.5) * rw * self.auto_scale;
            let dy = (v - 0.5) * rh * self.auto_scale;
            let rx = dx * self.cos_a - dy * self.sin_a;
            let ry = dx * self.sin_a + dy * self.cos_a;
            u = rx / rw + 0.5;
            v = ry / rh + 0.5;
        }

        // 3. Flips.
        if self.flip_h {
            u = 1.0 - u;
        }
        if self.flip_v {
            v = 1.0 - v;
        }

        // 4. Inverse 90° clockwise quarter turns.
        let (su, sv) = match self.rotate_90 {
            1 => (v, 1.0 - u),
            2 => (1.0 - u, 1.0 - v),
            3 => (1.0 - v, u),
            _ => (u, v),
        };

        (su * self.src_w - 0.5, sv * self.src_h - 0.5)
    }
}

#[inline]
fn sample_linear_bilinear(src: &LinearBuffer, x: f32, y: f32) -> [f32; 3] {
    let max_x = (src.width - 1) as f32;
    let max_y = (src.height - 1) as f32;
    let cx = x.clamp(0.0, max_x);
    let cy = y.clamp(0.0, max_y);
    let x0 = cx.floor() as usize;
    let y0 = cy.floor() as usize;
    let x1 = (x0 + 1).min(src.width as usize - 1);
    let y1 = (y0 + 1).min(src.height as usize - 1);
    let fx = cx - x0 as f32;
    let fy = cy - y0 as f32;

    let w = src.width as usize;
    let p00 = src.pixels[y0 * w + x0];
    let p10 = src.pixels[y0 * w + x1];
    let p01 = src.pixels[y1 * w + x0];
    let p11 = src.pixels[y1 * w + x1];

    let mut out = [0.0_f32; 3];
    for c in 0..3 {
        let top = p00[c] + (p10[c] - p00[c]) * fx;
        let bot = p01[c] + (p11[c] - p01[c]) * fx;
        out[c] = top + (bot - top) * fy;
    }
    out
}

#[inline]
fn sample_rgba8_bilinear_linear(
    rgba: &[u8],
    width: u32,
    height: u32,
    x: f32,
    y: f32,
    lut: &[f32; 256],
) -> [f32; 3] {
    let max_x = (width - 1) as f32;
    let max_y = (height - 1) as f32;
    let cx = x.clamp(0.0, max_x);
    let cy = y.clamp(0.0, max_y);
    let x0 = cx.floor() as usize;
    let y0 = cy.floor() as usize;
    let x1 = (x0 + 1).min(width as usize - 1);
    let y1 = (y0 + 1).min(height as usize - 1);
    let fx = cx - x0 as f32;
    let fy = cy - y0 as f32;

    let w = width as usize;
    let i00 = (y0 * w + x0) * 4;
    let i10 = (y0 * w + x1) * 4;
    let i01 = (y1 * w + x0) * 4;
    let i11 = (y1 * w + x1) * 4;

    let mut out = [0.0_f32; 3];
    for c in 0..3 {
        let p00 = lut[rgba[i00 + c] as usize];
        let p10 = lut[rgba[i10 + c] as usize];
        let p01 = lut[rgba[i01 + c] as usize];
        let p11 = lut[rgba[i11 + c] as usize];
        let top = p00 + (p10 - p00) * fx;
        let bot = p01 + (p11 - p01) * fx;
        out[c] = top + (bot - top) * fy;
    }
    out
}

/// Builds a linear `f32` proxy buffer downscaled to fit within `max_edge` using parallel area/bilinear sampling.
fn build_linear_proxy(rgba: &[u8], src_w: u32, src_h: u32, max_edge: u32) -> LinearBuffer {
    let lut = srgb8_lut();
    let long = src_w.max(src_h);
    let (dst_w, dst_h) = if long > max_edge {
        let scale = max_edge as f32 / long as f32;
        (
            ((src_w as f32 * scale).round() as u32).max(1),
            ((src_h as f32 * scale).round() as u32).max(1),
        )
    } else {
        (src_w, src_h)
    };

    let mut pixels = vec![[0.0_f32; 3]; (dst_w as usize) * (dst_h as usize)];
    let num_threads = worker_count(dst_h);
    let rows_per_chunk = (dst_h as usize).div_ceil(num_threads);
    let same_size = dst_w == src_w && dst_h == src_h;

    thread::scope(|s| {
        for (chunk_idx, chunk) in pixels
            .chunks_mut(rows_per_chunk * (dst_w as usize))
            .enumerate()
        {
            let y_start = chunk_idx * rows_per_chunk;
            let row_count = chunk.len() / (dst_w as usize);
            s.spawn(move || {
                if same_size {
                    for local_y in 0..row_count {
                        let y = y_start + local_y;
                        let dst_row = &mut chunk
                            [local_y * (dst_w as usize)..(local_y + 1) * (dst_w as usize)];
                        let src_row_off = y * (src_w as usize) * 4;
                        for (x, slot) in dst_row.iter_mut().enumerate() {
                            let i = src_row_off + x * 4;
                            *slot = [
                                lut[rgba[i] as usize],
                                lut[rgba[i + 1] as usize],
                                lut[rgba[i + 2] as usize],
                            ];
                        }
                    }
                } else {
                    let sx_scale = src_w as f32 / dst_w as f32;
                    let sy_scale = src_h as f32 / dst_h as f32;
                    for local_y in 0..row_count {
                        let y = y_start + local_y;
                        let dst_row = &mut chunk
                            [local_y * (dst_w as usize)..(local_y + 1) * (dst_w as usize)];
                        let sy0 = ((y as f32 * sy_scale).floor() as usize).min(src_h as usize - 1);
                        let sy1 = (((y + 1) as f32 * sy_scale).ceil() as usize)
                            .clamp(sy0 + 1, src_h as usize);
                        for (x, slot) in dst_row.iter_mut().enumerate() {
                            let sx0 =
                                ((x as f32 * sx_scale).floor() as usize).min(src_w as usize - 1);
                            let sx1 = (((x + 1) as f32 * sx_scale).ceil() as usize)
                                .clamp(sx0 + 1, src_w as usize);
                            let mut acc = [0.0_f32; 3];
                            let mut count = 0.0_f32;
                            for yy in sy0..sy1 {
                                let row_off = yy * (src_w as usize) * 4;
                                for xx in sx0..sx1 {
                                    let i = row_off + xx * 4;
                                    acc[0] += lut[rgba[i] as usize];
                                    acc[1] += lut[rgba[i + 1] as usize];
                                    acc[2] += lut[rgba[i + 2] as usize];
                                    count += 1.0;
                                }
                            }
                            let inv = 1.0 / count.max(1.0);
                            *slot = [acc[0] * inv, acc[1] * inv, acc[2] * inv];
                        }
                    }
                }
            });
        }
    });

    LinearBuffer {
        width: dst_w,
        height: dst_h,
        pixels,
    }
}

fn downsample_linear(src: &LinearBuffer, max_edge: u32) -> LinearBuffer {
    let long = src.width.max(src.height);
    let scale = max_edge as f32 / long as f32;
    let dst_w = ((src.width as f32 * scale).round() as u32).max(1);
    let dst_h = ((src.height as f32 * scale).round() as u32).max(1);
    let mut pixels = vec![[0.0_f32; 3]; (dst_w as usize) * (dst_h as usize)];
    let sx_scale = src.width as f32 / dst_w as f32;
    let sy_scale = src.height as f32 / dst_h as f32;

    for y in 0..(dst_h as usize) {
        let sy = (y as f32 + 0.5) * sy_scale - 0.5;
        for x in 0..(dst_w as usize) {
            let sx = (x as f32 + 0.5) * sx_scale - 0.5;
            pixels[y * (dst_w as usize) + x] = sample_linear_bilinear(src, sx, sy);
        }
    }

    LinearBuffer {
        width: dst_w,
        height: dst_h,
        pixels,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kalab_core::lut::BuiltinLut;

    #[test]
    fn identity_recipe_preserves_pixel_exactly() {
        let recipe = EditRecipe::default();
        assert_eq!(eval_pixel_srgb8([24, 128, 231], &recipe), [24, 128, 231]);
    }

    #[test]
    fn plus_one_ev_doubles_linear_luminance() {
        let mut recipe = EditRecipe::default();
        recipe.light.exposure = 1.0;
        let out = eval_global_tone_color_linear([0.18, 0.18, 0.18], &recipe);
        for c in out {
            assert!((c - 0.36).abs() < 1e-6, "expected 0.36, got {c}");
        }
    }

    #[test]
    fn minus_hundred_saturation_produces_neutral_gray() {
        let mut recipe = EditRecipe::default();
        recipe.color.saturation = -100.0;
        let out = eval_global_tone_color_linear([0.8, 0.2, 0.1], &recipe);
        assert!((out[0] - out[1]).abs() < 1e-4);
        assert!((out[1] - out[2]).abs() < 1e-4);
    }

    #[test]
    fn hsl_hue_shift_moves_blue_without_shifting_neutral_gray() {
        let mut recipe = EditRecipe::default();
        recipe.hsl.bands[HslChannel::Blue.index()].hue = 80.0;

        let gray = eval_global_tone_color_linear([0.25, 0.25, 0.25], &recipe);
        assert!((gray[0] - gray[1]).abs() < 1e-4);
        assert!((gray[1] - gray[2]).abs() < 1e-4);

        let blue_in = [0.05, 0.15, 0.85];
        let blue_out = eval_global_tone_color_linear(blue_in, &recipe);
        assert!((blue_out[0] - blue_in[0]).abs() > 0.02 || (blue_out[1] - blue_in[1]).abs() > 0.02);
    }

    #[test]
    fn lut_and_hsl_stack_and_bake_cleanly() {
        let mut recipe = EditRecipe::default();
        recipe.light.exposure = 0.25;
        recipe.hsl.bands[HslChannel::Orange.index()].saturation = 20.0;
        recipe.lut.intensity = 75.0;
        let lut = Lut3D::builtin(BuiltinLut::KodakWarm);

        let baked = bake_cube_lut("Test Baked", 17, &recipe, Some(&lut));
        assert_eq!(baked.size, 17);
        let text = baked.to_cube_string();
        let parsed = Lut3D::parse_cube(&text).expect("valid baked cube");
        assert_eq!(parsed.size, 17);
    }

    #[test]
    fn preview_and_export_match_dimensions_after_rotation_and_crop() {
        let rgba = vec![128u8; 200 * 100 * 4];
        let img = WorkingImage::from_rgba8(200, 100, rgba);
        let mut recipe = EditRecipe::default();
        recipe.geometry.rotate_90 = 1;
        recipe.geometry.crop = kalab_core::recipe::CropRect {
            x: 0.1,
            y: 0.1,
            w: 0.5,
            h: 0.5,
        };
        let frame = render_export(&img, &recipe, None, None);
        assert_eq!(frame.width, 50);
        assert_eq!(frame.height, 100);
    }

    #[test]
    fn tone_curve_adjusts_shadows_and_per_channel_red() {
        let mut recipe = EditRecipe::default();
        recipe
            .curves
            .insert_point(kalab_core::curve::CurveChannel::Master, 0.25, 0.14);
        recipe
            .curves
            .insert_point(kalab_core::curve::CurveChannel::Red, 0.5, 0.68);
        let dark = eval_pixel_srgb8([64, 64, 64], &recipe);
        assert!(dark[1] < 50, "expected shadow darken, got {dark:?}");
        let mid = eval_pixel_srgb8([128, 128, 128], &recipe);
        assert!(
            mid[0] > mid[1] + 20,
            "expected red channel boost, got {mid:?}"
        );
    }

    #[test]
    fn three_way_grading_tints_shadows_cool_and_highlights_warm() {
        let mut recipe = EditRecipe::default();
        recipe.grading.shadows = kalab_core::recipe::ColorWheel::new(205.0, 50.0, 0.0);
        recipe.grading.highlights = kalab_core::recipe::ColorWheel::new(40.0, 50.0, 0.0);

        let shadow = eval_pixel_srgb8([48, 48, 48], &recipe);
        assert!(
            shadow[2] > shadow[0] + 5,
            "expected cool shadow tint, got {shadow:?}"
        );

        let hi = eval_pixel_srgb8([215, 215, 215], &recipe);
        assert!(
            hi[0] > hi[2] + 5,
            "expected warm highlight tint, got {hi:?}"
        );
    }

    #[test]
    fn post_crop_vignette_darkens_corners_while_preserving_center() {
        let rgba = vec![160u8; 120 * 80 * 4];
        let img = WorkingImage::from_rgba8(120, 80, rgba);
        let mut recipe = EditRecipe::default();
        recipe.effects.vignette_amount = -60.0;
        let frame = render_export(&img, &recipe, None, None);
        let center_idx = (40 * 120 + 60) * 4;
        let corner_idx = 0;
        assert!(
            frame.rgba[center_idx] >= 156,
            "center should remain bright: {}",
            frame.rgba[center_idx]
        );
        assert!(
            frame.rgba[corner_idx] < 110,
            "corner should darken significantly: {}",
            frame.rgba[corner_idx]
        );
    }

    #[test]
    fn film_grain_is_deterministic_and_adds_midtone_texture() {
        let rgba = vec![128u8; 96 * 64 * 4];
        let img = WorkingImage::from_rgba8(96, 64, rgba);
        let mut recipe = EditRecipe::default();
        recipe.effects.grain_amount = 45.0;
        recipe.effects.grain_size = 30.0;
        let a = render_export(&img, &recipe, None, None);
        let b = render_export(&img, &recipe, None, None);
        assert_eq!(a.rgba, b.rgba, "grain must be deterministic");
        let min_v = a
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[0])
            .min()
            .unwrap();
        let max_v = a
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[0])
            .max()
            .unwrap();
        assert!(
            max_v > min_v + 12,
            "grain should produce visible tonal variation: min={min_v}, max={max_v}"
        );
    }
}
