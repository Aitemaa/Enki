//! Linear-f32 non-destructive image processing DAG and golden reference kernels.

use kalab_core::color::{
    linear_srgb_to_oklab, linear_to_srgb, oklab_to_linear_srgb, srgb_to_linear,
};
use kalab_core::recipe::EditRecipe;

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

/// 256-bin RGB histogram accumulated during final output transform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Histogram256 {
    pub r: [u32; 256],
    pub g: [u32; 256],
    pub b: [u32; 256],
}

impl Default for Histogram256 {
    fn default() -> Self {
        Self {
            r: [0; 256],
            g: [0; 256],
            b: [0; 256],
        }
    }
}

/// Evaluates Stage 5 (Global Tone & Color) for a single linear RGB pixel.
///
/// Reference scalar path used for golden accuracy tests and SIMD parity verification.
#[inline]
pub fn eval_global_tone_color_linear(mut rgb: [f32; 3], recipe: &EditRecipe) -> [f32; 3] {
    // 1. Exposure: physically linear 2^EV gain.
    if recipe.light.exposure != 0.0 {
        let gain = 2.0_f32.powf(recipe.light.exposure);
        rgb[0] *= gain;
        rgb[1] *= gain;
        rgb[2] *= gain;
    }

    // 2. Contrast: power-curve pivoted at 18% middle gray in linear space.
    if recipe.light.contrast != 0.0 {
        let pivot = 0.18_f32;
        let power = 1.0 + (recipe.light.contrast / 100.0) * 0.75;
        for c in &mut rgb {
            let v = (*c).max(0.0);
            *c = if v > 0.0 {
                pivot * (v / pivot).powf(power)
            } else {
                0.0
            };
        }
    }

    // 3. Perceptual Saturation in Oklab (preserves hue & lightness).
    if recipe.color.saturation != 0.0 {
        let mut lab = linear_srgb_to_oklab(rgb);
        let sat_scale = (1.0 + recipe.color.saturation / 100.0).max(0.0);
        lab[1] *= sat_scale;
        lab[2] *= sat_scale;
        rgb = oklab_to_linear_srgb(lab);
    }

    rgb
}

/// Converts an 8-bit sRGB pixel through the global tone/color reference kernel and back to sRGB u8.
pub fn eval_pixel_srgb8(rgb: [u8; 3], recipe: &EditRecipe) -> [u8; 3] {
    let lin = [
        srgb_to_linear(rgb[0] as f32 / 255.0),
        srgb_to_linear(rgb[1] as f32 / 255.0),
        srgb_to_linear(rgb[2] as f32 / 255.0),
    ];
    let out = eval_global_tone_color_linear(lin, recipe);
    [
        (linear_to_srgb(out[0]) * 255.0).round().clamp(0.0, 255.0) as u8,
        (linear_to_srgb(out[1]) * 255.0).round().clamp(0.0, 255.0) as u8,
        (linear_to_srgb(out[2]) * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
