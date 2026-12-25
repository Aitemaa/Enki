//! Branch-free scalar approximations written so LLVM vectorizes them inside fixed-size loops.

use std::sync::LazyLock;

use enki_core::color::srgb_to_linear;

pub static SRGB8_LIN: LazyLock<[f32; 256]> =
    LazyLock::new(|| std::array::from_fn(|i| srgb_to_linear(i as f32 / 255.0)));

pub static SRGB16_LIN: LazyLock<Box<[f32]>> = LazyLock::new(|| {
    (0..65_536)
        .map(|i| srgb_to_linear(i as f32 / 65_535.0))
        .collect()
});

const ROUND_MAGIC: f32 = 12_582_912.0;

#[inline(always)]
pub fn fmax(a: f32, b: f32) -> f32 {
    if a > b { a } else { b }
}

#[inline(always)]
pub fn fmin(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}

#[inline(always)]
pub fn sat(x: f32) -> f32 {
    fmin(fmax(x, 0.0), 1.0)
}

/// `2^x` with ~1e-7 relative error; exact at integers.
#[inline(always)]
pub fn exp2(x: f32) -> f32 {
    let x = fmin(fmax(x, -60.0), 60.0);
    let t = x + ROUND_MAGIC;
    let f = x - (t - ROUND_MAGIC);
    let p = 1.0
        + f * (std::f32::consts::LN_2
            + f * (0.240_226_5
                + f * (0.055_504_11
                    + f * (0.009_618_129 + f * (0.001_333_356 + f * 0.000_154_04)))));
    p * f32::from_bits(t.to_bits().wrapping_add(127) << 23)
}

/// `log2(x)` for positive finite `x`.
#[inline(always)]
pub fn log2(x: f32) -> f32 {
    let bits = x.to_bits() as i32;
    let e = (bits - 0x3F35_04F3) >> 23;
    let m = f32::from_bits((bits - (e << 23)) as u32);
    let t = (m - 1.0) / (m + 1.0);
    let t2 = t * t;
    e as f32
        + t * (2.885_39
            + t2 * (0.961_796_7 + t2 * (0.577_078_04 + t2 * (0.412_198_6 + t2 * 0.320_598_9))))
}

#[inline(always)]
pub fn srgb_encode(v: f32) -> f32 {
    let v = sat(v);
    let hi = 1.055 * exp2(log2(fmax(v, 1e-6)) * (1.0 / 2.4)) - 0.055;
    let lo = 12.92 * v;
    if v <= 0.003_130_8 { lo } else { hi }
}

#[inline(always)]
pub fn srgb_decode(v: f32) -> f32 {
    let v = sat(v);
    let hi = exp2(log2((v + 0.055) * (1.0 / 1.055)) * 2.4);
    let lo = v * (1.0 / 12.92);
    if v <= 0.040_45 { lo } else { hi }
}

/// Cube root for `x >= 0`; zero below.
#[inline(always)]
pub fn cbrt(x: f32) -> f32 {
    let s = fmax(x, 1e-12);
    let y = f32::from_bits(s.to_bits() / 3 + 0x2a51_7d47);
    let y = (2.0 * y + s / (y * y)) * (1.0 / 3.0);
    let y = (2.0 * y + s / (y * y)) * (1.0 / 3.0);
    if x <= 0.0 { 0.0 } else { y }
}

/// `sin`/`cos` for `|x| <= 1.7`.
#[inline(always)]
pub fn sin_cos(x: f32) -> (f32, f32) {
    let x2 = x * x;
    let s = x
        * (1.0
            + x2 * (-1.0 / 6.0
                + x2 * (1.0 / 120.0 + x2 * (-1.0 / 5040.0 + x2 * (1.0 / 362_880.0)))));
    let c = 1.0 + x2 * (-0.5 + x2 * (1.0 / 24.0 + x2 * (-1.0 / 720.0 + x2 * (1.0 / 40_320.0))));
    (s, c)
}

/// `atan2(y, x)` as a turn fraction in `[0, 1]`.
#[inline(always)]
pub fn hue_turn(y: f32, x: f32) -> f32 {
    let (ax, ay) = (x.abs(), y.abs());
    let a = fmin(ax, ay) / fmax(fmax(ax, ay), 1e-12);
    let s = a * a;
    let r = ((-0.046_496_474 * s + 0.159_314_22) * s - 0.327_622_77) * s * a + a;
    let r = if ay > ax {
        std::f32::consts::FRAC_PI_2 - r
    } else {
        r
    };
    let r = if x < 0.0 { std::f32::consts::PI - r } else { r };
    let r = if y < 0.0 {
        std::f32::consts::TAU - r
    } else {
        r
    };
    r * (1.0 / std::f32::consts::TAU)
}

#[inline(always)]
pub fn smooth01(t: f32) -> f32 {
    let t = sat(t);
    t * t * (3.0 - 2.0 * t)
}

#[inline(always)]
pub fn luma(r: f32, g: f32, b: f32) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

#[inline(always)]
pub fn oklab(r: f32, g: f32, b: f32) -> [f32; 3] {
    let l = cbrt(0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b);
    let m = cbrt(0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b);
    let s = cbrt(0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b);
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// Integer lattice hash in `[-1, 1]`.
#[inline(always)]
pub fn hash2(ix: u32, iy: u32) -> f32 {
    let n = ix
        .wrapping_mul(374_761_393)
        .wrapping_add(iy.wrapping_mul(668_265_263));
    let n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    let n = n ^ (n >> 16);
    ((n & 0x00FF_FFFF) as i32 as f32) * (2.0 / 16_777_215.0) - 1.0
}

/// Floor for `0 <= x < 2^22`, returned as both integer and float.
#[inline(always)]
pub fn floor_pos(x: f32) -> (u32, f32) {
    const M: f32 = 8_388_608.0;
    let t = x + M;
    let n = t - M;
    let over = n > x;
    let i = (t.to_bits() & 0x007F_FFFF).wrapping_sub(over as u32);
    (i, if over { n - 1.0 } else { n })
}

#[inline(always)]
pub fn value_noise(x: f32, y: f32) -> f32 {
    let (x0, xf) = floor_pos(x);
    let (y0, yf) = floor_pos(y);
    let sx = smooth01(x - xf);
    let sy = smooth01(y - yf);
    let n00 = hash2(x0, y0);
    let n10 = hash2(x0.wrapping_add(1), y0);
    let n01 = hash2(x0, y0.wrapping_add(1));
    let n11 = hash2(x0.wrapping_add(1), y0.wrapping_add(1));
    let a = n00 + (n10 - n00) * sx;
    let b = n01 + (n11 - n01) * sx;
    a + (b - a) * sy
}

#[cfg(test)]
mod tests {
    use super::*;
    use enki_core::color::linear_to_srgb;

    #[test]
    fn approximations_match_std() {
        for i in 1..4000 {
            let x = i as f32 * 0.0011;
            assert!(
                (log2(x) - x.log2()).abs() < 2e-6 * x.log2().abs().max(1.0),
                "{x}"
            );
            let e = (i as f32 - 2000.0) * 0.005;
            assert!((exp2(e) / e.exp2() - 1.0).abs() < 1e-6, "{e}");
            assert!((cbrt(x) / x.cbrt() - 1.0).abs() < 2e-6, "{x}");
        }
        assert_eq!(exp2(1.0), 2.0);
        for i in 0..=1000 {
            let v = i as f32 / 1000.0;
            assert!((srgb_encode(v) - linear_to_srgb(v)).abs() < 2e-6, "{v}");
            assert!((srgb_decode(v) - srgb_to_linear(v)).abs() < 2e-6, "{v}");
            let a = v * std::f32::consts::TAU;
            assert!(
                (hue_turn(a.sin(), a.cos()) - v).abs() < 3e-4 || v > 0.999,
                "{v}"
            );
            let s = (v - 0.5) * 3.4;
            assert!((sin_cos(s).0 - s.sin()).abs() < 1e-5);
            assert!((sin_cos(s).1 - s.cos()).abs() < 6e-5);
            let p = v * 5000.0;
            assert_eq!(floor_pos(p), (p.floor() as u32, p.floor()));
        }
    }
}
