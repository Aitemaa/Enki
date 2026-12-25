//! Detail, Optics, Perspective, Masking, Healing, and Point Color recipe data.
//!
//! Mask and heal coordinates live in *source space*: pixels of the upright source divided by its
//! long edge, so they survive crop, rotation, and resolution changes.

use crate::curve::{CurvePoint, ToneCurveParams, default_curve_points, sanitize_points};

macro_rules! params {
    ($(#[$m:meta])* $name:ident { $($field:ident : $lo:expr, $hi:expr, $def:expr;)* }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq)]
        pub struct $name { $(pub $field: f32,)* }

        impl Default for $name {
            fn default() -> Self { Self { $($field: $def,)* } }
        }

        impl $name {
            pub fn clamp_in_place(&mut self) {
                $(self.$field = finite_or(self.$field, $def).clamp($lo, $hi);)*
            }
        }
    };
}

pub(crate) fn finite_or(v: f32, default: f32) -> f32 {
    if v.is_finite() { v } else { default }
}

params! {
    /// Capture sharpening and noise reduction.
    DetailParams {
        sharpen_amount: 0.0, 150.0, 0.0;
        sharpen_radius: 0.5, 3.0, 1.0;
        sharpen_detail: 0.0, 100.0, 25.0;
        sharpen_masking: 0.0, 100.0, 0.0;
        nr_luma: 0.0, 100.0, 0.0;
        nr_luma_detail: 0.0, 100.0, 50.0;
        nr_luma_contrast: 0.0, 100.0, 0.0;
        nr_color: 0.0, 100.0, 0.0;
        nr_color_detail: 0.0, 100.0, 50.0;
        nr_color_smooth: 0.0, 100.0, 50.0;
    }
}

impl DetailParams {
    pub fn is_identity(&self) -> bool {
        self.sharpen_amount == 0.0 && !self.has_noise_reduction()
    }

    pub fn has_noise_reduction(&self) -> bool {
        self.nr_luma > 0.0 || self.nr_color > 0.0
    }
}

params! {
    /// Lens corrections: lateral CA, defringe, radial distortion, and lens vignetting.
    OpticsParams {
        ca_red: -100.0, 100.0, 0.0;
        ca_blue: -100.0, 100.0, 0.0;
        defringe_purple: 0.0, 100.0, 0.0;
        defringe_green: 0.0, 100.0, 0.0;
        distortion: -100.0, 100.0, 0.0;
        vignette: -100.0, 100.0, 0.0;
        vignette_midpoint: 0.0, 100.0, 50.0;
    }
}

impl OpticsParams {
    pub fn is_identity(&self) -> bool {
        self.ca_red == 0.0
            && self.ca_blue == 0.0
            && self.defringe_purple == 0.0
            && self.defringe_green == 0.0
            && self.distortion == 0.0
            && self.vignette == 0.0
    }
}

params! {
    /// Manual perspective correction applied together with straighten.
    PerspectiveParams {
        vertical: -100.0, 100.0, 0.0;
        horizontal: -100.0, 100.0, 0.0;
        aspect: -100.0, 100.0, 0.0;
        scale: 50.0, 150.0, 100.0;
        offset_x: -100.0, 100.0, 0.0;
        offset_y: -100.0, 100.0, 0.0;
    }
}

impl PerspectiveParams {
    pub fn is_identity(&self) -> bool {
        *self == Self::default()
    }
}

/// Surgical shift applied around one eyedropper-sampled Oklab color.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointColor {
    pub lab: [f32; 3],
    pub hue: f32,
    pub sat: f32,
    pub lum: f32,
    pub range: f32,
    pub falloff: f32,
}

impl PointColor {
    pub const MAX: usize = 8;

    pub fn new(lab: [f32; 3]) -> Self {
        Self {
            lab,
            hue: 0.0,
            sat: 0.0,
            lum: 0.0,
            range: 50.0,
            falloff: 50.0,
        }
    }

    pub fn is_identity(&self) -> bool {
        self.hue == 0.0 && self.sat == 0.0 && self.lum == 0.0
    }

    pub fn clamp_in_place(&mut self) {
        for v in &mut self.lab {
            *v = finite_or(*v, 0.0).clamp(-1.5, 1.5);
        }
        for v in [&mut self.hue, &mut self.sat, &mut self.lum] {
            *v = finite_or(*v, 0.0).clamp(-100.0, 100.0);
        }
        self.range = finite_or(self.range, 50.0).clamp(0.0, 100.0);
        self.falloff = finite_or(self.falloff, 50.0).clamp(0.0, 100.0);
    }
}

/// How a mask component combines with the components before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MaskOp {
    #[default]
    Add,
    Subtract,
    Intersect,
}

impl MaskOp {
    pub const ALL: [Self; 3] = [Self::Add, Self::Subtract, Self::Intersect];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Add => "Add",
            Self::Subtract => "Subtract",
            Self::Intersect => "Intersect",
        }
    }

    #[inline]
    pub fn combine(self, acc: f32, v: f32) -> f32 {
        match self {
            Self::Add => 1.0 - (1.0 - acc) * (1.0 - v),
            Self::Subtract => acc * (1.0 - v),
            Self::Intersect => acc * v,
        }
    }
}

/// Vector brush stroke; `radius` is in source-space units.
#[derive(Debug, Clone, PartialEq)]
pub struct BrushStroke {
    pub points: Vec<[f32; 2]>,
    pub radius: f32,
    pub feather: f32,
    pub flow: f32,
    pub erase: bool,
}

/// Geometric or range-based mask source.
#[derive(Debug, Clone, PartialEq)]
pub enum MaskShape {
    /// Full strength at `from`, fading to zero at `to`.
    Linear {
        from: [f32; 2],
        to: [f32; 2],
    },
    Radial {
        center: [f32; 2],
        radius: [f32; 2],
        angle_deg: f32,
        feather: f32,
    },
    Brush {
        strokes: Vec<BrushStroke>,
    },
    /// Perceptual luminance window `0..=100` with a smooth falloff.
    LumaRange {
        lo: f32,
        hi: f32,
        falloff: f32,
    },
    ColorRange {
        lab: [f32; 3],
        range: f32,
    },
}

/// Mask tools offered in the Masking panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaskKind {
    Linear,
    Radial,
    Brush,
    Luma,
    Color,
}

impl MaskKind {
    pub const ALL: [Self; 5] = [
        Self::Linear,
        Self::Radial,
        Self::Brush,
        Self::Luma,
        Self::Color,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::Radial => "Radial",
            Self::Brush => "Brush",
            Self::Luma => "Luminance",
            Self::Color => "Color",
        }
    }

    /// Default shape for a source of `aspect = [w, h] / long_edge`.
    pub fn default_shape(self, aspect: [f32; 2]) -> MaskShape {
        let [w, h] = aspect;
        match self {
            Self::Linear => MaskShape::Linear {
                from: [w * 0.5, h * 0.15],
                to: [w * 0.5, h * 0.55],
            },
            Self::Radial => MaskShape::Radial {
                center: [w * 0.5, h * 0.5],
                radius: [w * 0.25, h * 0.25],
                angle_deg: 0.0,
                feather: 50.0,
            },
            Self::Brush => MaskShape::Brush {
                strokes: Vec::new(),
            },
            Self::Luma => MaskShape::LumaRange {
                lo: 60.0,
                hi: 100.0,
                falloff: 20.0,
            },
            Self::Color => MaskShape::ColorRange {
                lab: [0.6, 0.0, 0.0],
                range: 40.0,
            },
        }
    }
}

impl MaskShape {
    pub fn kind(&self) -> MaskKind {
        match self {
            Self::Linear { .. } => MaskKind::Linear,
            Self::Radial { .. } => MaskKind::Radial,
            Self::Brush { .. } => MaskKind::Brush,
            Self::LumaRange { .. } => MaskKind::Luma,
            Self::ColorRange { .. } => MaskKind::Color,
        }
    }

    fn clamp_in_place(&mut self) {
        let pt = |p: &mut [f32; 2]| {
            for v in p {
                *v = finite_or(*v, 0.5).clamp(-4.0, 5.0);
            }
        };
        match self {
            Self::Linear { from, to } => {
                pt(from);
                pt(to);
            }
            Self::Radial {
                center,
                radius,
                angle_deg,
                feather,
            } => {
                pt(center);
                for r in radius {
                    *r = finite_or(*r, 0.25).clamp(0.005, 4.0);
                }
                *angle_deg = finite_or(*angle_deg, 0.0).rem_euclid(360.0);
                *feather = finite_or(*feather, 50.0).clamp(0.0, 100.0);
            }
            Self::Brush { strokes } => {
                strokes.retain(|s| !s.points.is_empty());
                for s in strokes {
                    s.points.iter_mut().for_each(pt);
                    s.radius = finite_or(s.radius, 0.05).clamp(0.001, 1.0);
                    s.feather = finite_or(s.feather, 50.0).clamp(0.0, 100.0);
                    s.flow = finite_or(s.flow, 100.0).clamp(1.0, 100.0);
                }
            }
            Self::LumaRange { lo, hi, falloff } => {
                *lo = finite_or(*lo, 0.0).clamp(0.0, 100.0);
                *hi = finite_or(*hi, 100.0).clamp(*lo, 100.0);
                *falloff = finite_or(*falloff, 20.0).clamp(0.0, 100.0);
            }
            Self::ColorRange { lab, range } => {
                for v in lab {
                    *v = finite_or(*v, 0.0).clamp(-1.5, 1.5);
                }
                *range = finite_or(*range, 40.0).clamp(1.0, 100.0);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MaskComponent {
    pub op: MaskOp,
    pub invert: bool,
    pub shape: MaskShape,
}

params! {
    /// Slider overrides blended in through a mask's alpha.
    LocalSliders {
        exposure: -5.0, 5.0, 0.0;
        contrast: -100.0, 100.0, 0.0;
        highlights: -100.0, 100.0, 0.0;
        shadows: -100.0, 100.0, 0.0;
        whites: -100.0, 100.0, 0.0;
        blacks: -100.0, 100.0, 0.0;
        temp: -100.0, 100.0, 0.0;
        tint: -100.0, 100.0, 0.0;
        saturation: -100.0, 100.0, 0.0;
        hue: -100.0, 100.0, 0.0;
        texture: -100.0, 100.0, 0.0;
        clarity: -100.0, 100.0, 0.0;
        dehaze: -100.0, 100.0, 0.0;
        sharpness: -100.0, 100.0, 0.0;
        noise: 0.0, 100.0, 0.0;
    }
}

/// Named mask: composed components plus the local adjustments they apply.
#[derive(Debug, Clone, PartialEq)]
pub struct Mask {
    pub name: String,
    pub enabled: bool,
    pub invert: bool,
    pub components: Vec<MaskComponent>,
    pub sliders: LocalSliders,
    pub curve: Vec<CurvePoint>,
}

impl Mask {
    pub fn new(name: String, shape: MaskShape) -> Self {
        Self {
            name,
            enabled: true,
            invert: false,
            components: vec![MaskComponent {
                op: MaskOp::Add,
                invert: false,
                shape,
            }],
            sliders: LocalSliders::default(),
            curve: default_curve_points(),
        }
    }

    pub fn has_curve(&self) -> bool {
        !ToneCurveParams::is_channel_identity(&self.curve)
    }

    pub fn has_effect(&self) -> bool {
        self.enabled
            && !self.components.is_empty()
            && (self.sliders != LocalSliders::default() || self.has_curve())
    }

    pub fn clamp_in_place(&mut self) {
        self.sliders.clamp_in_place();
        sanitize_points(&mut self.curve);
        for c in &mut self.components {
            c.shape.clamp_in_place();
        }
    }
}

/// One heal or clone stroke; the patch source sits at `offset` from every painted point.
#[derive(Debug, Clone, PartialEq)]
pub struct HealSpot {
    pub clone_mode: bool,
    pub points: Vec<[f32; 2]>,
    pub offset: [f32; 2],
    pub radius: f32,
    pub feather: f32,
    pub opacity: f32,
}

impl HealSpot {
    pub fn clamp_in_place(&mut self) {
        for p in self.points.iter_mut().chain([&mut self.offset]) {
            for v in p {
                *v = finite_or(*v, 0.0).clamp(-2.0, 2.0);
            }
        }
        self.radius = finite_or(self.radius, 0.02).clamp(0.001, 0.5);
        self.feather = finite_or(self.feather, 50.0).clamp(0.0, 100.0);
        self.opacity = finite_or(self.opacity, 100.0).clamp(0.0, 100.0);
    }
}

/// White balance starting points offered in the Color panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WbPreset {
    AsShot,
    Auto,
    Daylight,
    Cloudy,
    Shade,
    Tungsten,
    Fluorescent,
}

impl WbPreset {
    pub const ALL: [Self; 7] = [
        Self::AsShot,
        Self::Auto,
        Self::Daylight,
        Self::Cloudy,
        Self::Shade,
        Self::Tungsten,
        Self::Fluorescent,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::AsShot => "As Shot",
            Self::Auto => "Auto",
            Self::Daylight => "Daylight",
            Self::Cloudy => "Cloudy",
            Self::Shade => "Shade",
            Self::Tungsten => "Tungsten",
            Self::Fluorescent => "Fluor.",
        }
    }

    /// `(temp, tint)`, or `None` for the solver-driven `Auto`.
    pub const fn values(self) -> Option<(f32, f32)> {
        match self {
            Self::AsShot => Some((0.0, 0.0)),
            Self::Auto => None,
            Self::Daylight => Some((6.0, 2.0)),
            Self::Cloudy => Some((18.0, 3.0)),
            Self::Shade => Some((34.0, 5.0)),
            Self::Tungsten => Some((-46.0, 0.0)),
            Self::Fluorescent => Some((-24.0, 14.0)),
        }
    }
}

/// Correlated color temperature shown for RAW files at a relative `temp` shift.
pub fn temp_to_kelvin(temp: f32) -> f32 {
    ((5500.0 * (temp / 100.0 * 1.45).exp2()) / 50.0).round() * 50.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_ops_compose_like_set_operations() {
        assert_eq!(MaskOp::Add.combine(0.5, 1.0), 1.0);
        assert_eq!(MaskOp::Subtract.combine(1.0, 1.0), 0.0);
        assert_eq!(MaskOp::Intersect.combine(1.0, 0.25), 0.25);
    }

    #[test]
    fn clamp_repairs_non_finite_and_out_of_range_values() {
        let mut d = DetailParams {
            sharpen_amount: f32::NAN,
            sharpen_radius: 99.0,
            ..Default::default()
        };
        d.clamp_in_place();
        assert_eq!(d.sharpen_amount, 0.0);
        assert_eq!(d.sharpen_radius, 3.0);

        let mut m = Mask::new(
            "x".into(),
            MaskShape::LumaRange {
                lo: 80.0,
                hi: 20.0,
                falloff: f32::INFINITY,
            },
        );
        m.clamp_in_place();
        assert_eq!(
            m.components[0].shape,
            MaskShape::LumaRange {
                lo: 80.0,
                hi: 80.0,
                falloff: 20.0
            }
        );
    }

    #[test]
    fn kelvin_scale_is_neutral_at_zero_and_monotonic() {
        assert_eq!(temp_to_kelvin(0.0), 5500.0);
        assert!(temp_to_kelvin(-100.0) < 2100.0);
        assert!(temp_to_kelvin(100.0) > 14_000.0);
    }
}
