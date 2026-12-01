//! Curated built-in starter presets and user preset domain definitions.

use crate::curve::{CurveChannel, CurvePoint};
use crate::recipe::{ColorWheel, CopyMask, EditRecipe, HslChannel};

/// A named reusable look preset (built-in or user-saved `.kalab-preset.json`).
#[derive(Debug, Clone, PartialEq)]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub category: String,
    pub recipe: EditRecipe,
    pub mask: CopyMask,
    pub builtin: bool,
    /// Subtle preview swatch accent RGB for preset cards in the UI.
    pub swatch_rgb: [u8; 3],
}

/// Curated built-in starter presets showcasing Light, Tone Curves, HSL, 3-Way Grading & Effects.
pub fn builtin_presets() -> Vec<Preset> {
    vec![
        editorial_warm(),
        cinematic_teal_orange(),
        portra_soft(),
        nordic_cool(),
        trix_mono(),
        vivid_landscape(),
    ]
}

/// Looks up a built-in preset by slug/name (case-insensitive).
pub fn find_builtin_preset(query: &str) -> Option<Preset> {
    let q = query.trim().to_ascii_lowercase();
    let q_slug = slugify_preset_name(&q);
    builtin_presets().into_iter().find(|p| {
        p.id == q || p.name.to_ascii_lowercase() == q || slugify_preset_name(&p.name) == q_slug
    })
}

fn editorial_warm() -> Preset {
    let mut r = EditRecipe::default();
    r.light.exposure = 0.25;
    r.light.contrast = 14.0;
    r.light.highlights = -32.0;
    r.light.shadows = 26.0;
    r.light.whites = 10.0;
    r.light.blacks = -8.0;
    r.curves.parametric.lights = 12.0;
    r.curves.parametric.darks = -10.0;
    r.color.temp = 14.0;
    r.color.tint = 4.0;
    r.color.vibrance = 18.0;
    r.hsl.bands[HslChannel::Blue.index()].hue = -14.0;
    r.hsl.bands[HslChannel::Blue.index()].luminance = -12.0;
    r.hsl.bands[HslChannel::Orange.index()].saturation = 10.0;
    r.grading.shadows = ColorWheel::new(220.0, 14.0, -4.0);
    r.grading.highlights = ColorWheel::new(42.0, 18.0, 4.0);
    r.effects.vignette_amount = -16.0;
    r.effects.grain_amount = 12.0;
    r.effects.grain_size = 22.0;

    Preset {
        id: "editorial".to_string(),
        name: "Editorial Warm".to_string(),
        category: "Color".to_string(),
        recipe: r,
        mask: CopyMask::default(),
        builtin: true,
        swatch_rgb: [0xD9, 0x9B, 0x5B],
    }
}

fn cinematic_teal_orange() -> Preset {
    let mut r = EditRecipe::default();
    r.light.contrast = 22.0;
    r.light.highlights = -40.0;
    r.light.shadows = 20.0;
    r.light.blacks = -14.0;
    r.curves.master = vec![
        CurvePoint::new(0.0, 0.04),
        CurvePoint::new(0.25, 0.20),
        CurvePoint::new(0.75, 0.80),
        CurvePoint::new(1.0, 0.96),
    ];
    r.color.temp = 8.0;
    r.color.vibrance = 14.0;
    r.color.saturation = -6.0;
    r.hsl.bands[HslChannel::Blue.index()].hue = -24.0;
    r.hsl.bands[HslChannel::Aqua.index()].saturation = 18.0;
    r.hsl.bands[HslChannel::Orange.index()].saturation = 16.0;
    r.grading.shadows = ColorWheel::new(198.0, 34.0, -6.0);
    r.grading.midtones = ColorWheel::new(34.0, 12.0, 0.0);
    r.grading.highlights = ColorWheel::new(38.0, 28.0, 6.0);
    r.grading.blending = 62.0;
    r.grading.balance = -12.0;
    r.effects.vignette_amount = -28.0;
    r.effects.vignette_feather = 64.0;
    r.effects.grain_amount = 18.0;

    Preset {
        id: "cinematic".to_string(),
        name: "Cinematic Teal".to_string(),
        category: "Cinema".to_string(),
        recipe: r,
        mask: CopyMask::default(),
        builtin: true,
        swatch_rgb: [0x3D, 0x9B, 0xA8],
    }
}

fn portra_soft() -> Preset {
    let mut r = EditRecipe::default();
    r.light.exposure = 0.20;
    r.light.contrast = -8.0;
    r.light.highlights = -22.0;
    r.light.shadows = 32.0;
    r.curves.master = vec![
        CurvePoint::new(0.0, 0.06),
        CurvePoint::new(0.22, 0.22),
        CurvePoint::new(0.78, 0.82),
        CurvePoint::new(1.0, 0.97),
    ];
    r.color.temp = 12.0;
    r.color.tint = 6.0;
    r.color.vibrance = 12.0;
    r.color.saturation = -8.0;
    r.hsl.bands[HslChannel::Green.index()].saturation = -22.0;
    r.hsl.bands[HslChannel::Orange.index()].luminance = 10.0;
    r.grading.shadows = ColorWheel::new(165.0, 10.0, 4.0);
    r.grading.highlights = ColorWheel::new(45.0, 16.0, 6.0);
    r.effects.grain_amount = 20.0;
    r.effects.grain_size = 28.0;

    Preset {
        id: "portra".to_string(),
        name: "Portra Soft".to_string(),
        category: "Film".to_string(),
        recipe: r,
        mask: CopyMask::default(),
        builtin: true,
        swatch_rgb: [0xDF, 0xB8, 0x96],
    }
}

fn nordic_cool() -> Preset {
    let mut r = EditRecipe::default();
    r.light.contrast = 16.0;
    r.light.highlights = -26.0;
    r.light.shadows = 18.0;
    r.curves.parametric.darks = -14.0;
    r.curves.parametric.lights = 10.0;
    r.color.temp = -18.0;
    r.color.tint = -4.0;
    r.color.saturation = -14.0;
    r.color.vibrance = 12.0;
    r.hsl.bands[HslChannel::Green.index()].saturation = -32.0;
    r.hsl.bands[HslChannel::Yellow.index()].saturation = -24.0;
    r.grading.shadows = ColorWheel::new(218.0, 26.0, -4.0);
    r.grading.highlights = ColorWheel::new(205.0, 10.0, 4.0);
    r.effects.vignette_amount = -20.0;

    Preset {
        id: "nordic".to_string(),
        name: "Nordic Cool".to_string(),
        category: "Color".to_string(),
        recipe: r,
        mask: CopyMask::default(),
        builtin: true,
        swatch_rgb: [0x6B, 0x8F, 0xB8],
    }
}

fn trix_mono() -> Preset {
    let mut r = EditRecipe::default();
    r.light.contrast = 28.0;
    r.light.highlights = -18.0;
    r.light.shadows = 14.0;
    r.light.whites = 18.0;
    r.light.blacks = -18.0;
    r.curves.insert_point(CurveChannel::Master, 0.25, 0.17);
    r.curves.insert_point(CurveChannel::Master, 0.75, 0.84);
    r.hsl.bw_mix = true;
    r.hsl.bands[HslChannel::Orange.index()].luminance = 18.0;
    r.hsl.bands[HslChannel::Blue.index()].luminance = -34.0;
    r.hsl.bands[HslChannel::Aqua.index()].luminance = -22.0;
    r.effects.vignette_amount = -24.0;
    r.effects.grain_amount = 34.0;
    r.effects.grain_size = 38.0;
    r.effects.grain_roughness = 62.0;

    Preset {
        id: "trix".to_string(),
        name: "Tri-X Mono".to_string(),
        category: "B&W".to_string(),
        recipe: r,
        mask: CopyMask::default(),
        builtin: true,
        swatch_rgb: [0x8E, 0x8C, 0x87],
    }
}

fn vivid_landscape() -> Preset {
    let mut r = EditRecipe::default();
    r.light.exposure = 0.15;
    r.light.contrast = 18.0;
    r.light.highlights = -38.0;
    r.light.shadows = 32.0;
    r.light.whites = 14.0;
    r.light.blacks = -10.0;
    r.curves.parametric.highlights = -10.0;
    r.curves.parametric.lights = 16.0;
    r.curves.parametric.darks = -12.0;
    r.color.vibrance = 28.0;
    r.hsl.bands[HslChannel::Blue.index()].saturation = 18.0;
    r.hsl.bands[HslChannel::Blue.index()].luminance = -16.0;
    r.hsl.bands[HslChannel::Green.index()].hue = 12.0;
    r.hsl.bands[HslChannel::Green.index()].saturation = 14.0;
    r.effects.vignette_amount = -14.0;
    r.effects.vignette_highlights = 40.0;

    Preset {
        id: "landscape".to_string(),
        name: "Vivid Alpine".to_string(),
        category: "Landscape".to_string(),
        recipe: r,
        mask: CopyMask::default(),
        builtin: true,
        swatch_rgb: [0x5B, 0xA6, 0x6E],
    }
}

/// Converts a preset name into a clean filename slug.
pub fn slugify_preset_name(name: &str) -> String {
    let mut slug = String::with_capacity(name.len());
    let mut last_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    let trimmed = slug.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "custom-preset".to_string()
    } else {
        trimmed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_presets_are_non_empty_and_clamped() {
        let presets = builtin_presets();
        assert_eq!(presets.len(), 6);
        for p in presets {
            assert!(!p.recipe.is_identity());
            let mut c = p.recipe.clone();
            c.clamp_in_place();
            assert_eq!(c, p.recipe);
        }
    }
}
