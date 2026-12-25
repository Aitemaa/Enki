//! Scene-referred linear RGB, sRGB transfer, Oklab/OkLCh, and chromatic adaptation math.

use std::f32::consts::TAU;

/// Convert a single sRGB channel `[0.0, 1.0]` to linear light.
#[inline]
pub fn srgb_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Convert a single linear light channel to sRGB `[0.0, 1.0]`.
#[inline]
pub fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Fast 256-entry sRGB u8 -> linear f32 lookup table.
pub fn build_srgb8_to_linear_lut() -> [f32; 256] {
    let mut lut = [0.0_f32; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        *slot = srgb_to_linear(i as f32 / 255.0);
    }
    lut
}

/// Fast 4096-entry linear `[0.0, 1.0]` -> sRGB `[0.0, 1.0]` lookup table.
pub fn build_linear_to_srgb_lut() -> [f32; 4096] {
    let mut lut = [0.0_f32; 4096];
    for (i, slot) in lut.iter_mut().enumerate() {
        *slot = linear_to_srgb(i as f32 / 4095.0);
    }
    lut
}

/// Convert linear sRGB `[r, g, b]` to perceptual Oklab `[L, a, b]` (Björn Ottosson).
#[inline]
pub fn linear_srgb_to_oklab(rgb: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = rgb;
    let l = 0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b;
    let m = 0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b;
    let s = 0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b;

    let l_ = l.cbrt();
    let m_ = m.cbrt();
    let s_ = s.cbrt();

    [
        0.210_454_26 * l_ + 0.793_617_8 * m_ - 0.004_072_047 * s_,
        1.977_998_5 * l_ - 2.428_592_2 * m_ + 0.450_593_7 * s_,
        0.025_904_037 * l_ + 0.782_771_77 * m_ - 0.808_675_77 * s_,
    ]
}

/// Convert perceptual Oklab `[L, a, b]` back to linear sRGB `[r, g, b]`.
#[inline]
pub fn oklab_to_linear_srgb(lab: [f32; 3]) -> [f32; 3] {
    let [cap_l, a, b] = lab;
    let l_ = cap_l + 0.396_337_78 * a + 0.215_803_76 * b;
    let m_ = cap_l - 0.105_561_346 * a - 0.063_854_17 * b;
    let s_ = cap_l - 0.089_484_18 * a - 1.291_485_5 * b;

    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;

    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
}

/// Convert Oklab `[L, a, b]` to OkLCh `[L, C, h_deg]` where `h_deg` is in `[0.0, 360.0)`.
#[inline]
pub fn oklab_to_oklch(lab: [f32; 3]) -> [f32; 3] {
    let c = (lab[1] * lab[1] + lab[2] * lab[2]).sqrt();
    let mut h = lab[2].atan2(lab[1]).to_degrees();
    if h < 0.0 {
        h += 360.0;
    }
    [lab[0], c, h]
}

/// Convert OkLCh `[L, C, h_deg]` back to Oklab `[L, a, b]`.
#[inline]
pub fn oklch_to_oklab(lch: [f32; 3]) -> [f32; 3] {
    let rad = lch[2].to_radians();
    [lch[0], lch[1] * rad.cos(), lch[1] * rad.sin()]
}

/// Rec.709 / sRGB linear luminance.
#[inline]
pub fn linear_luma(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// Computes luminance-normalized linear RGB gains for relative Temp (`-100..=100`)
/// and Tint (`-100..=100`) white balance shifts.
#[inline]
pub fn white_balance_gains(temp: f32, tint: f32) -> [f32; 3] {
    let t = (temp / 100.0).clamp(-1.0, 1.0);
    let m = (tint / 100.0).clamp(-1.0, 1.0);
    // Warm (+temp) boosts R and reduces B; magenta (+tint) boosts R/B relative to G.
    let r = (2.0_f32).powf(0.45 * t + 0.22 * m);
    let g = (2.0_f32).powf(-0.32 * m);
    let b = (2.0_f32).powf(-0.55 * t + 0.22 * m);
    let norm = linear_luma([r, g, b]).max(1e-5);
    [r / norm, g / norm, b / norm]
}

/// `(temp, tint)` whose gains turn the sampled linear color neutral gray.
pub fn solve_white_balance(rgb: [f32; 3]) -> (f32, f32) {
    let [r, g, b] = rgb.map(|v| if v.is_finite() { v.max(1e-5) } else { 1e-5 });
    let t = (b / r).log2().clamp(-1.0, 1.0);
    let m = (((g / r).log2() - 0.45 * t) / 0.54).clamp(-1.0, 1.0);
    (t * 100.0, m * 100.0)
}

/// Smooth raised-cosine angular weight between two hues in degrees, zero outside `half_width`.
#[inline]
pub fn hue_band_weight(hue_deg: f32, center_deg: f32, half_width_deg: f32) -> f32 {
    let mut diff = (hue_deg - center_deg).rem_euclid(360.0);
    if diff > 180.0 {
        diff = 360.0 - diff;
    }
    if diff >= half_width_deg {
        0.0
    } else {
        0.5 * (1.0 + ((diff / half_width_deg) * (TAU * 0.5)).cos())
    }
}

/// Converts HSV (`hue_deg` in `[0, 360)`, `sat` and `val` in `[0, 1]`) to sRGB `[0, 1]`.
#[inline]
pub fn hsv_to_srgb(hue_deg: f32, sat: f32, val: f32) -> [f32; 3] {
    let h = hue_deg.rem_euclid(360.0) / 60.0;
    let s = sat.clamp(0.0, 1.0);
    let v = val.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = if h < 1.0 {
        (c, x, 0.0)
    } else if h < 2.0 {
        (x, c, 0.0)
    } else if h < 3.0 {
        (0.0, c, x)
    } else if h < 4.0 {
        (0.0, x, c)
    } else if h < 5.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    [r + m, g + m, b + m]
}

/// Converts a Lightroom-style color wheel `(hue_deg, sat 0..100)` into a perceptual Oklab `(a, b)` tint vector.
#[inline]
pub fn grading_wheel_to_oklab_ab(hue_deg: f32, sat_100: f32) -> [f32; 2] {
    let s = (sat_100 / 100.0).clamp(0.0, 1.0);
    if s <= 1e-5 {
        return [0.0, 0.0];
    }
    let srgb = hsv_to_srgb(hue_deg, 1.0, 0.85);
    let lin = [
        srgb_to_linear(srgb[0]),
        srgb_to_linear(srgb[1]),
        srgb_to_linear(srgb[2]),
    ];
    let lab = linear_srgb_to_oklab(lin);
    let len = (lab[1] * lab[1] + lab[2] * lab[2]).sqrt().max(1e-5);
    // Normalize unit direction in Oklab chroma plane, scaled smoothly by wheel saturation.
    let strength = s * 0.135;
    [(lab[1] / len) * strength, (lab[2] / len) * strength]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srgb_linear_round_trip() {
        for i in 0..=255 {
            let s = i as f32 / 255.0;
            let back = linear_to_srgb(srgb_to_linear(s));
            assert!((back - s).abs() < 1e-5, "failed at {s}: got {back}");
        }
    }

    #[test]
    fn oklab_round_trip_precision() {
        let samples = [
            [0.0, 0.0, 0.0],
            [1.0, 1.0, 1.0],
            [0.18, 0.18, 0.18],
            [0.9, 0.15, 0.18],
            [0.12, 0.65, 0.32],
            [0.08, 0.22, 0.88],
        ];
        for rgb in samples {
            let back = oklab_to_linear_srgb(linear_srgb_to_oklab(rgb));
            for c in 0..3 {
                assert!(
                    (back[c] - rgb[c]).abs() < 1e-5,
                    "oklab drift on {rgb:?}: got {back:?}"
                );
            }
        }
    }

    #[test]
    fn wb_zero_is_unity_and_luma_preserving() {
        let g = white_balance_gains(0.0, 0.0);
        for c in g {
            assert!((c - 1.0).abs() < 1e-6);
        }
        let warm = white_balance_gains(45.0, -20.0);
        assert!((linear_luma(warm) - 1.0).abs() < 1e-5);
        assert!(warm[0] > warm[2]);
    }

    #[test]
    fn eyedropper_turns_a_cast_gray_card_neutral() {
        for card in [[0.24, 0.18, 0.12], [0.14, 0.19, 0.22], [0.2, 0.16, 0.2]] {
            let (temp, tint) = solve_white_balance(card);
            let gains = white_balance_gains(temp, tint);
            let out: [f32; 3] = std::array::from_fn(|i| card[i] * gains[i]);
            assert!((out[0] / out[1] - 1.0).abs() < 1e-3, "{card:?} -> {out:?}");
            assert!((out[2] / out[1] - 1.0).abs() < 1e-3, "{card:?} -> {out:?}");
        }
        assert_eq!(solve_white_balance([0.18; 3]), (0.0, 0.0));
    }

    #[test]
    fn hue_band_wraps_around_zero() {
        assert!(
            (hue_band_weight(355.0, 5.0, 30.0) - hue_band_weight(15.0, 5.0, 30.0)).abs() < 1e-5
        );
        assert_eq!(hue_band_weight(180.0, 0.0, 45.0), 0.0);
    }
}
