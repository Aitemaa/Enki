//! One-click tone and white balance solvers.

use enki_core::color::{linear_luma, linear_srgb_to_oklab, linear_to_srgb, solve_white_balance};
use enki_core::recipe::{EditRecipe, LightParams};

use crate::WorkingImage;
use crate::eval_global_tone_color_linear;

/// Solves the Light sliders from luminance percentiles, evaluated through the real tone stage.
pub fn auto_tone(image: &WorkingImage) -> LightParams {
    let mut luma: Vec<f32> = image
        .smallest()
        .pixels
        .iter()
        .step_by(3)
        .map(|&p| linear_luma(p).max(0.0))
        .collect();
    if luma.is_empty() {
        return LightParams::default();
    }
    luma.sort_by(f32::total_cmp);
    let pct = |q: f32| luma[((luma.len() - 1) as f32 * q) as usize];
    let (lo, shadow, mid, high, hi) = (pct(0.003), pct(0.08), pct(0.5), pct(0.92), pct(0.997));

    let shown = |light: LightParams, y: f32| {
        let recipe = EditRecipe {
            light,
            ..Default::default()
        };
        linear_to_srgb(eval_global_tone_color_linear([y; 3], &recipe)[1])
    };
    let solve = |range: (f32, f32), hits: &dyn Fn(f32) -> bool| {
        let (mut a, mut b) = range;
        for _ in 0..12 {
            let m = 0.5 * (a + b);
            if hits(m) { b = m } else { a = m }
        }
        0.5 * (a + b)
    };

    let mut light = LightParams::default();
    // Meter the midtones toward middle gray, at reduced strength so mood survives.
    let ev = 0.55 * (0.19 / mid.max(0.003)).log2();
    light.exposure = ((ev.clamp(-1.6, 1.6) * 20.0).round()) / 20.0;

    let spread = linear_to_srgb(high) - linear_to_srgb(shadow);
    light.contrast = ((0.62 - spread) * 60.0).clamp(-12.0, 28.0).round();
    let bright = shown(light, high);
    light.highlights = (-(bright - 0.78) * 260.0).clamp(-60.0, 12.0).round();
    let dark = shown(light, shadow);
    light.shadows = ((0.16 - dark) * 300.0).clamp(-8.0, 45.0).round();
    light.whites = solve((-40.0, 40.0), &|v| {
        shown(LightParams { whites: v, ..light }, hi) >= 0.975
    })
    .round();
    light.blacks = solve((-40.0, 30.0), &|v| {
        shown(LightParams { blacks: v, ..light }, lo) >= 0.03
    })
    .round();
    light
}

/// Estimates `(temp, tint)` that neutralize the scene, trusting near-gray pixels most.
pub fn auto_white_balance(image: &WorkingImage) -> (f32, f32) {
    let mut sum = [0.0_f64; 3];
    let mut weight = 0.0_f64;
    for p in image.smallest().pixels.iter().step_by(3) {
        let lab = linear_srgb_to_oklab(p.map(|v| v.max(0.0)));
        if !(0.25..0.97).contains(&lab[0]) {
            continue;
        }
        let chroma = lab[1].hypot(lab[2]) / lab[0];
        let w = (-(chroma / 0.06).powi(2)).exp() as f64 + 0.01;
        let y = linear_luma(*p).max(1e-4) as f64;
        for (s, v) in sum.iter_mut().zip(p) {
            *s += *v as f64 / y * w;
        }
        weight += w;
    }
    if weight <= 0.0 {
        return (0.0, 0.0);
    }
    let (temp, tint) = solve_white_balance(sum.map(|s| (s / weight) as f32));
    (
        (temp * 0.9).clamp(-60.0, 60.0).round(),
        (tint * 0.9).clamp(-50.0, 50.0).round(),
    )
}
