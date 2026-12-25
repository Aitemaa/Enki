//! Declarative slider metadata, value getters/setters, and formatting for Enki Darkroom's UI.

use crate::local::MaskShape;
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

/// Typed identifier for every editable slider in Enki Darkroom.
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
    Texture,
    Clarity,
    Dehaze,
    Detail(DetailField),
    Optics(OpticsField),
    Perspective(PerspectiveField),
    /// Point color parameter by swatch index.
    Point(u8, PointField),
    /// Local mask slider by mask index.
    Local(u8, LocalField),
    /// Shape parameter by mask and component index.
    Shape(u8, u8, ShapeField),
    /// Heal spot parameter by spot index.
    Heal(u8, HealField),
    /// Brush/heal tool setting held by the UI rather than the recipe.
    Tool(ToolField),
}

macro_rules! slider_fields {
    ($(#[$m:meta])* $name:ident, $all:ident: $n:expr => { $($var:ident $field:ident $label:literal $lo:expr, $hi:expr, $def:expr, $step:expr, $dec:expr, $style:ident;)* }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name { $($var,)* }

        impl $name {
            pub const ALL: [Self; $n] = [$(Self::$var,)*];

            const fn spec(self, id: SliderId) -> SliderSpec {
                match self {
                    $(Self::$var => SliderSpec {
                        id,
                        label: $label,
                        min: $lo,
                        max: $hi,
                        default: $def,
                        step: $step,
                        decimals: $dec,
                        style: SliderTrackStyle::$style,
                    },)*
                }
            }
        }
    };
}

macro_rules! slider_accessors {
    ($name:ident, $target:ty => { $($var:ident $field:ident;)* }) => {
        impl $name {
            pub fn get(self, t: &$target) -> f32 {
                match self { $(Self::$var => t.$field,)* }
            }

            pub fn slot(self, t: &mut $target) -> &mut f32 {
                match self { $(Self::$var => &mut t.$field,)* }
            }
        }
    };
}

macro_rules! bound_fields {
    ($name:ident, $target:ty, $n:expr => { $($var:ident $field:ident $label:literal $lo:expr, $hi:expr, $def:expr, $step:expr, $dec:expr, $style:ident;)* }) => {
        slider_fields!($name, ALL: $n => { $($var $field $label $lo, $hi, $def, $step, $dec, $style;)* });
        slider_accessors!($name, $target => { $($var $field;)* });
    };
}

bound_fields!(DetailField, crate::local::DetailParams, 10 => {
    SharpenAmount sharpen_amount "Amount" 0.0, 150.0, 0.0, 1.0, 0, Neutral;
    SharpenRadius sharpen_radius "Radius" 0.5, 3.0, 1.0, 0.1, 1, Neutral;
    SharpenDetail sharpen_detail "Detail" 0.0, 100.0, 25.0, 1.0, 0, Neutral;
    SharpenMasking sharpen_masking "Masking" 0.0, 100.0, 0.0, 1.0, 0, Neutral;
    NrLuma nr_luma "Luminance" 0.0, 100.0, 0.0, 1.0, 0, Neutral;
    NrLumaDetail nr_luma_detail "Detail" 0.0, 100.0, 50.0, 1.0, 0, Neutral;
    NrLumaContrast nr_luma_contrast "Contrast" 0.0, 100.0, 0.0, 1.0, 0, Neutral;
    NrColor nr_color "Color" 0.0, 100.0, 0.0, 1.0, 0, Saturation;
    NrColorDetail nr_color_detail "Detail" 0.0, 100.0, 50.0, 1.0, 0, Neutral;
    NrColorSmooth nr_color_smooth "Smoothness" 0.0, 100.0, 50.0, 1.0, 0, Neutral;
});

bound_fields!(OpticsField, crate::local::OpticsParams, 7 => {
    CaRed ca_red "Red / Cyan" -100.0, 100.0, 0.0, 1.0, 0, Neutral;
    CaBlue ca_blue "Blue / Yellow" -100.0, 100.0, 0.0, 1.0, 0, TempBlueAmber;
    DefringePurple defringe_purple "Purple Fringe" 0.0, 100.0, 0.0, 1.0, 0, Neutral;
    DefringeGreen defringe_green "Green Fringe" 0.0, 100.0, 0.0, 1.0, 0, Neutral;
    Distortion distortion "Distortion" -100.0, 100.0, 0.0, 1.0, 0, Neutral;
    Vignette vignette "Vignetting" -100.0, 100.0, 0.0, 1.0, 0, Neutral;
    VignetteMidpoint vignette_midpoint "Midpoint" 0.0, 100.0, 50.0, 1.0, 0, Neutral;
});

bound_fields!(PerspectiveField, crate::local::PerspectiveParams, 6 => {
    Vertical vertical "Vertical" -100.0, 100.0, 0.0, 1.0, 0, Neutral;
    Horizontal horizontal "Horizontal" -100.0, 100.0, 0.0, 1.0, 0, Neutral;
    Aspect aspect "Aspect" -100.0, 100.0, 0.0, 1.0, 0, Neutral;
    Scale scale "Scale" 50.0, 150.0, 100.0, 1.0, 0, Neutral;
    OffsetX offset_x "X Offset" -100.0, 100.0, 0.0, 1.0, 0, Neutral;
    OffsetY offset_y "Y Offset" -100.0, 100.0, 0.0, 1.0, 0, Neutral;
});

bound_fields!(PointField, crate::local::PointColor, 5 => {
    Hue hue "Hue Shift" -100.0, 100.0, 0.0, 1.0, 0, HueSpectrum;
    Sat sat "Sat Shift" -100.0, 100.0, 0.0, 1.0, 0, Saturation;
    Lum lum "Lum Shift" -100.0, 100.0, 0.0, 1.0, 0, Luminance;
    Range range "Range" 0.0, 100.0, 50.0, 1.0, 0, Neutral;
    Falloff falloff "Falloff" 0.0, 100.0, 50.0, 1.0, 0, Neutral;
});

bound_fields!(LocalField, crate::local::LocalSliders, 15 => {
    Exposure exposure "Exposure" -5.0, 5.0, 0.0, 0.05, 2, Neutral;
    Contrast contrast "Contrast" -100.0, 100.0, 0.0, 1.0, 0, Neutral;
    Highlights highlights "Highlights" -100.0, 100.0, 0.0, 1.0, 0, Neutral;
    Shadows shadows "Shadows" -100.0, 100.0, 0.0, 1.0, 0, Neutral;
    Whites whites "Whites" -100.0, 100.0, 0.0, 1.0, 0, Neutral;
    Blacks blacks "Blacks" -100.0, 100.0, 0.0, 1.0, 0, Neutral;
    Temp temp "Temp" -100.0, 100.0, 0.0, 1.0, 0, TempBlueAmber;
    Tint tint "Tint" -100.0, 100.0, 0.0, 1.0, 0, TintGreenMagenta;
    Saturation saturation "Saturation" -100.0, 100.0, 0.0, 1.0, 0, Saturation;
    Hue hue "Hue" -100.0, 100.0, 0.0, 1.0, 0, HueSpectrum;
    Texture texture "Texture" -100.0, 100.0, 0.0, 1.0, 0, Neutral;
    Clarity clarity "Clarity" -100.0, 100.0, 0.0, 1.0, 0, Neutral;
    Dehaze dehaze "Dehaze" -100.0, 100.0, 0.0, 1.0, 0, Neutral;
    Sharpness sharpness "Sharpness" -100.0, 100.0, 0.0, 1.0, 0, Neutral;
    Noise noise "Noise" 0.0, 100.0, 0.0, 1.0, 0, Neutral;
});

slider_fields!(ShapeField, ALL: 5 => {
    Feather feather "Feather" 0.0, 100.0, 50.0, 1.0, 0, Neutral;
    LumaLo lo "From" 0.0, 100.0, 60.0, 1.0, 0, Luminance;
    LumaHi hi "To" 0.0, 100.0, 100.0, 1.0, 0, Luminance;
    LumaFalloff falloff "Falloff" 0.0, 100.0, 20.0, 1.0, 0, Neutral;
    ColorRange range "Refine" 1.0, 100.0, 40.0, 1.0, 0, Neutral;
});

slider_fields!(HealField, ALL: 3 => {
    Size size "Size" 1.0, 100.0, 12.0, 1.0, 0, Neutral;
    Feather feather "Feather" 0.0, 100.0, 50.0, 1.0, 0, Neutral;
    Opacity opacity "Opacity" 0.0, 100.0, 100.0, 1.0, 0, Neutral;
});

slider_fields!(ToolField, ALL: 6 => {
    BrushSize size "Size" 1.0, 100.0, 25.0, 1.0, 0, Neutral;
    BrushFeather feather "Feather" 0.0, 100.0, 60.0, 1.0, 0, Neutral;
    BrushFlow flow "Flow" 1.0, 100.0, 100.0, 1.0, 0, Neutral;
    HealSize size "Size" 1.0, 100.0, 12.0, 1.0, 0, Neutral;
    HealFeather feather "Feather" 0.0, 100.0, 50.0, 1.0, 0, Neutral;
    HealOpacity opacity "Opacity" 0.0, 100.0, 100.0, 1.0, 0, Neutral;
});

/// Converts a `1..=100` brush size to a source-space radius and back (`size²` for fine control).
pub fn size_to_radius(size: f32) -> f32 {
    let t = (size / 100.0).clamp(0.01, 1.0);
    0.002 + t * t * 0.248
}

pub fn radius_to_size(radius: f32) -> f32 {
    (((radius - 0.002) / 0.248).max(0.0).sqrt() * 100.0).clamp(1.0, 100.0)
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
            Self::GradingLum(wheel) => SliderSpec {
                id: self,
                label: match wheel {
                    GradingWheelKind::Shadows => "Shadow Luminance",
                    GradingWheelKind::Midtones => "Midtone Luminance",
                    GradingWheelKind::Highlights => "Highlight Luminance",
                    GradingWheelKind::Global => "Luminance",
                },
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
            Self::Texture => SliderSpec {
                id: self,
                label: "Texture",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::Clarity => SliderSpec {
                id: self,
                label: "Clarity",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::Dehaze => SliderSpec {
                id: self,
                label: "Dehaze",
                min: -100.0,
                max: 100.0,
                default: 0.0,
                step: 1.0,
                decimals: 0,
                style: SliderTrackStyle::Neutral,
            },
            Self::Detail(f) => f.spec(self),
            Self::Optics(f) => f.spec(self),
            Self::Perspective(f) => f.spec(self),
            Self::Point(_, f) => f.spec(self),
            Self::Local(_, f) => f.spec(self),
            Self::Shape(_, _, f) => f.spec(self),
            Self::Heal(_, f) => f.spec(self),
            Self::Tool(f) => f.spec(self),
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
            Self::Texture => recipe.effects.texture,
            Self::Clarity => recipe.effects.clarity,
            Self::Dehaze => recipe.effects.dehaze,
            Self::Detail(f) => f.get(&recipe.detail),
            Self::Optics(f) => f.get(&recipe.optics),
            Self::Perspective(f) => f.get(&recipe.geometry.perspective),
            Self::Point(i, f) => recipe
                .point_colors
                .get(i as usize)
                .map_or(self.spec().default, |p| f.get(p)),
            Self::Local(i, f) => recipe
                .masks
                .get(i as usize)
                .map_or(self.spec().default, |m| f.get(&m.sliders)),
            Self::Shape(i, c, f) => recipe
                .masks
                .get(i as usize)
                .and_then(|m| m.components.get(c as usize))
                .and_then(|c| shape_value(&c.shape, f))
                .unwrap_or(self.spec().default),
            Self::Heal(i, f) => {
                recipe
                    .heals
                    .get(i as usize)
                    .map_or(self.spec().default, |h| match f {
                        HealField::Size => radius_to_size(h.radius),
                        HealField::Feather => h.feather,
                        HealField::Opacity => h.opacity,
                    })
            }
            Self::Tool(_) => self.spec().default,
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
            Self::Texture => recipe.effects.texture = v,
            Self::Clarity => recipe.effects.clarity = v,
            Self::Dehaze => recipe.effects.dehaze = v,
            Self::Detail(f) => *f.slot(&mut recipe.detail) = v,
            Self::Optics(f) => *f.slot(&mut recipe.optics) = v,
            Self::Perspective(f) => *f.slot(&mut recipe.geometry.perspective) = v,
            Self::Point(i, f) => {
                if let Some(p) = recipe.point_colors.get_mut(i as usize) {
                    *f.slot(p) = v;
                }
            }
            Self::Local(i, f) => {
                if let Some(m) = recipe.masks.get_mut(i as usize) {
                    *f.slot(&mut m.sliders) = v;
                }
            }
            Self::Shape(i, c, f) => {
                if let Some(c) = recipe
                    .masks
                    .get_mut(i as usize)
                    .and_then(|m| m.components.get_mut(c as usize))
                {
                    set_shape_value(&mut c.shape, f, v);
                }
            }
            Self::Heal(i, f) => {
                if let Some(h) = recipe.heals.get_mut(i as usize) {
                    match f {
                        HealField::Size => h.radius = size_to_radius(v),
                        HealField::Feather => h.feather = v,
                        HealField::Opacity => h.opacity = v,
                    }
                }
            }
            Self::Tool(_) => {}
        }
    }

    pub fn format_value(self, value: f32) -> String {
        let s = self.spec();
        match self {
            Self::Exposure | Self::Local(_, LocalField::Exposure) => {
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
fn shape_value(shape: &MaskShape, f: ShapeField) -> Option<f32> {
    match (shape, f) {
        (MaskShape::Radial { feather, .. }, ShapeField::Feather) => Some(*feather),
        (MaskShape::LumaRange { lo, .. }, ShapeField::LumaLo) => Some(*lo),
        (MaskShape::LumaRange { hi, .. }, ShapeField::LumaHi) => Some(*hi),
        (MaskShape::LumaRange { falloff, .. }, ShapeField::LumaFalloff) => Some(*falloff),
        (MaskShape::ColorRange { range, .. }, ShapeField::ColorRange) => Some(*range),
        _ => None,
    }
}

fn set_shape_value(shape: &mut MaskShape, f: ShapeField, v: f32) {
    match (shape, f) {
        (MaskShape::Radial { feather, .. }, ShapeField::Feather) => *feather = v,
        (MaskShape::LumaRange { lo, hi, .. }, ShapeField::LumaLo) => *lo = v.min(*hi),
        (MaskShape::LumaRange { lo, hi, .. }, ShapeField::LumaHi) => *hi = v.max(*lo),
        (MaskShape::LumaRange { falloff, .. }, ShapeField::LumaFalloff) => *falloff = v,
        (MaskShape::ColorRange { range, .. }, ShapeField::ColorRange) => *range = v,
        _ => {}
    }
}
