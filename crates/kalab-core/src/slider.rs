//! Declarative slider metadata, value getters/setters, and formatting for Kalab's darkroom UI.

use crate::recipe::{EditRecipe, GradingWheelKind, HslChannel};

/// Visual track styling hint for darkroom sliders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SliderTrackStyle {
    Neutral,
    TempBlueAmber,
    TintGreenMagenta,
    HueSpectrum,
    Saturation,
    Luminance,
}

/// Typed identifier for every editable slider in Kalab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SliderId {
    Exposure,
    Contrast,
    Highlights,
    Shadows,
    Whites,
    Blacks,
    CurveHighlights,
    CurveLights,
    CurveDarks,
    CurveShadows,
    Temp,
    Tint,
    Vibrance,
    Saturation,
    HslHue(HslChannel),
    HslSat(HslChannel),
    HslLum(HslChannel),
    GradingLum(GradingWheelKind),
    GradingBlending,
    GradingBalance,
    LutIntensity,
    VignetteAmount,
    VignetteMidpoint,
    VignetteRoundness,
    VignetteFeather,
    VignetteHighlights,
    GrainAmount,
    GrainSize,
    GrainRoughness,
    Straighten,
}

/// Static specification of a slider's range, step, label, and visual style.
#[derive(Debug, Clone, Copy)]
pub struct SliderSpec {
    pub id: SliderId,
    pub label: &'static str,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub step: f32,
    pub decimals: u8,
    pub style: SliderTrackStyle,
}

impl SliderId {
    pub const LIGHT_SLIDERS: [Self; 6] = [
        Self::Exposure,
        Self::Contrast,
        Self::Highlights,
        Self::Shadows,
        Self::Whites,
        Self::Blacks,
    ];

    pub const CURVE_PARAM_SLIDERS: [Self; 4] = [
        Self::CurveHighlights,
        Self::CurveLights,
        Self::CurveDarks,
        Self::CurveShadows,
    ];

    pub const COLOR_SLIDERS: [Self; 4] = [Self::Temp, Self::Tint, Self::Vibrance, Self::Saturation];

    pub const VIGNETTE_SLIDERS: [Self; 5] = [
        Self::VignetteAmount,
        Self::VignetteMidpoint,
        Self::VignetteRoundness,
        Self::VignetteFeather,
        Self::VignetteHighlights,
    ];

    pub const GRAIN_SLIDERS: [Self; 3] = [Self::GrainAmount, Self::GrainSize, Self::GrainRoughness];

    pub const fn hsl_sliders(ch: HslChannel) -> [Self; 3] {
        [Self::HslHue(ch), Self::HslSat(ch), Self::HslLum(ch)]
    }

    pub const fn spec(self) -> SliderSpec {
        match self {
            Self::Exposure => SliderSpec {
                id: self,
                label: "Exposure",
                min: -5.0,
                max: 5.0,
                default: 0.0,
                step: 0.05,
                decimals: 2,
                style: SliderTrackStyle::Neutral,
            },
            Self::Contrast => SliderSpec {
                id: self,
                label: "Contrast",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::Highlights => SliderSpec {
                id: self,
                label: "Highlights",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::Shadows => SliderSpec {
                id: self,
                label: "Shadows",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::Whites => SliderSpec {
                id: self,
                label: "Whites",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::Blacks => SliderSpec {
                id: self,
                label: "Blacks",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::CurveHighlights => SliderSpec {
                id: self,
                label: "Highlights",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::CurveLights => SliderSpec {
                id: self,
                label: "Lights",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::CurveDarks => SliderSpec {
                id: self,
                label: "Darks",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::CurveShadows => SliderSpec {
                id: self,
                label: "Shadows",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::Temp => SliderSpec {
                id: self,
                label: "Temp",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::TempBlueAmber,
            },
            Self::Tint => SliderSpec {
                id: self,
                label: "Tint",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::TintGreenMagenta,
            },
            Self::Vibrance => SliderSpec {
                id: self,
                label: "Vibrance",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Saturation,
            },
            Self::Saturation => SliderSpec {
                id: self,
                label: "Saturation",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Saturation,
            },
            Self::HslHue(_) => SliderSpec {
                id: self,
                label: "Hue",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::HueSpectrum,
            },
            Self::HslSat(_) => SliderSpec {
                id: self,
                label: "Saturation",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Saturation,
            },
            Self::HslLum(_) => SliderSpec {
                id: self,
                label: "Luminance",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Luminance,
            },
            Self::GradingLum(_) => SliderSpec {
                id: self,
                label: "Luminance",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Luminance,
            },
            Self::GradingBlending => SliderSpec {
                id: self,
                label: "Blending",
                min: 0.0,
                max: 100.0,
                default: 50.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::GradingBalance => SliderSpec {
                id: self,
                label: "Balance",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::LutIntensity => SliderSpec {
                id: self,
                label: "Intensity",
                min: 0.0,
                max: 200.0,
                default: 100.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::VignetteAmount => SliderSpec {
                id: self,
                label: "Amount",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::VignetteMidpoint => SliderSpec {
                id: self,
                label: "Midpoint",
                min: 0.0,
                max: 100.0,
                default: 50.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::VignetteRoundness => SliderSpec {
                id: self,
                label: "Roundness",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::VignetteFeather => SliderSpec {
                id: self,
                label: "Feather",
                min: 0.0,
                max: 100.0,
                default: 50.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::VignetteHighlights => SliderSpec {
                id: self,
                label: "Highlights",
                min: 0.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::GrainAmount => SliderSpec {
                id: self,
                label: "Amount",
                min: 0.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::GrainSize => SliderSpec {
                id: self,
                label: "Size",
                min: 0.0,
                max: 100.0,
                default: 25.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::GrainRoughness => SliderSpec {
                id: self,
                label: "Roughness",
                min: 0.0,
                max: 100.0,
                default: 50.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::Straighten => SliderSpec {
                id: self,
                label: "Straighten",
                min: -45.0,
                max: 45.0,
                default: 0.0,
                step: 0.25,
                decimals: 1,
                style: SliderTrackStyle::Neutral,
            },
        }
    }

    pub fn get(self, recipe: &EditRecipe) -> f32 {
        match self {
            Self::Exposure => recipe.light.exposure,
            Self::Contrast => recipe.light.contrast,
            Self::Highlights => recipe.light.highlights,
            Self::Shadows => recipe.light.shadows,
            Self::Whites => recipe.light.whites,
            Self::Blacks => recipe.light.blacks,
            Self::CurveHighlights => recipe.curves.parametric.highlights,
            Self::CurveLights => recipe.curves.parametric.lights,
            Self::CurveDarks => recipe.curves.parametric.darks,
            Self::CurveShadows => recipe.curves.parametric.shadows,
            Self::Temp => recipe.color.temp,
            Self::Tint => recipe.color.tint,
            Self::Vibrance => recipe.color.vibrance,
            Self::Saturation => recipe.color.saturation,
            Self::HslHue(ch) => recipe.hsl.bands[ch.index()].hue,
            Self::HslSat(ch) => recipe.hsl.bands[ch.index()].saturation,
            Self::HslLum(ch) => recipe.hsl.bands[ch.index()].luminance,
            Self::GradingLum(k) => recipe.grading.wheel(k).lum,
            Self::GradingBlending => recipe.grading.blending,
            Self::GradingBalance => recipe.grading.balance,
            Self::LutIntensity => recipe.lut.intensity,
            Self::VignetteAmount => recipe.effects.vignette_amount,
            Self::VignetteMidpoint => recipe.effects.vignette_midpoint,
            Self::VignetteRoundness => recipe.effects.vignette_roundness,
            Self::VignetteFeather => recipe.effects.vignette_feather,
            Self::VignetteHighlights => recipe.effects.vignette_highlights,
            Self::GrainAmount => recipe.effects.grain_amount,
            Self::GrainSize => recipe.effects.grain_size,
            Self::GrainRoughness => recipe.effects.grain_roughness,
            Self::Straighten => recipe.geometry.straighten_deg,
        }
    }

    pub fn set(self, recipe: &mut EditRecipe, value: f32) {
        let s = self.spec();
        let v = value.clamp(s.min, s.max);
        match self {
            Self::Exposure => recipe.light.exposure = v,
            Self::Contrast => recipe.light.contrast = v,
            Self::Highlights => recipe.light.highlights = v,
            Self::Shadows => recipe.light.shadows = v,
            Self::Whites => recipe.light.whites = v,
            Self::Blacks => recipe.light.blacks = v,
            Self::CurveHighlights => recipe.curves.parametric.highlights = v,
            Self::CurveLights => recipe.curves.parametric.lights = v,
            Self::CurveDarks => recipe.curves.parametric.darks = v,
            Self::CurveShadows => recipe.curves.parametric.shadows = v,
            Self::Temp => recipe.color.temp = v,
            Self::Tint => recipe.color.tint = v,
            Self::Vibrance => recipe.color.vibrance = v,
            Self::Saturation => recipe.color.saturation = v,
            Self::HslHue(ch) => recipe.hsl.bands[ch.index()].hue = v,
            Self::HslSat(ch) => recipe.hsl.bands[ch.index()].saturation = v,
            Self::HslLum(ch) => recipe.hsl.bands[ch.index()].luminance = v,
            Self::GradingLum(k) => recipe.grading.wheel_mut(k).lum = v,
            Self::GradingBlending => recipe.grading.blending = v,
            Self::GradingBalance => recipe.grading.balance = v,
            Self::LutIntensity => recipe.lut.intensity = v,
            Self::VignetteAmount => recipe.effects.vignette_amount = v,
            Self::VignetteMidpoint => recipe.effects.vignette_midpoint = v,
            Self::VignetteRoundness => recipe.effects.vignette_roundness = v,
            Self::VignetteFeather => recipe.effects.vignette_feather = v,
            Self::VignetteHighlights => recipe.effects.vignette_highlights = v,
            Self::GrainAmount => recipe.effects.grain_amount = v,
            Self::GrainSize => recipe.effects.grain_size = v,
            Self::GrainRoughness => recipe.effects.grain_roughness = v,
            Self::Straighten => recipe.geometry.straighten_deg = v,
        }
    }

    pub fn format_value(self, value: f32) -> String {
        let s = self.spec();
        match self {
            Self::Exposure => {
                if value > 0.005 {
                    format!("+{value:.2}")
                } else if value < -0.005 {
                    format!("{value:.2}")
                } else {
                    "0.00".to_string()
                }
            }
            Self::LutIntensity => format!("{}%", value.round() as i32),
            Self::Straighten => {
                if value > 0.05 {
                    format!("+{value:.1}°")
                } else if value < -0.05 {
                    format!("{value:.1}°")
                } else {
                    "0.0°".to_string()
                }
            }
            _ => {
                if s.decimals == 0 {
                    let i = value.round() as i32;
                    if s.min < 0.0 && i > 0 {
                        format!("+{i}")
                    } else {
                        format!("{i}")
                    }
                } else {
                    format!("{value:.1}")
                }
            }
        }
    }

    /// Maps a value to `[0.0, 1.0]` normalized track position.
    pub fn value_to_norm(self, value: f32) -> f32 {
        let s = self.spec();
        ((value - s.min) / (s.max - s.min)).clamp(0.0, 1.0)
    }

    /// Maps a `[0.0, 1.0]` normalized track position back to a value.
    pub fn norm_to_value(self, norm: f32) -> f32 {
        let s = self.spec();
        s.min + norm.clamp(0.0, 1.0) * (s.max - s.min)
    }
}
