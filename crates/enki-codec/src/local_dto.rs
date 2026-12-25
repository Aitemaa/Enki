//! JSON shapes for the Detail, Optics, Perspective, Masking, Healing, and Point Color recipe data.

use enki_core::curve::CurvePoint;
use enki_core::local::{
    BrushStroke, DetailParams, HealSpot, LocalSliders, Mask, MaskComponent, MaskOp, MaskShape,
    OpticsParams, PerspectiveParams, PointColor,
};
use serde::{Deserialize, Serialize};

macro_rules! mirror {
    ($dto:ident <=> $core:ident { $($field:ident),* $(,)? }) => {
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        #[serde(default)]
        pub struct $dto { $($field: f32,)* }

        impl Default for $dto {
            fn default() -> Self { Self::from(&$core::default()) }
        }

        impl From<&$core> for $dto {
            fn from(c: &$core) -> Self { Self { $($field: c.$field,)* } }
        }

        impl From<$dto> for $core {
            fn from(d: $dto) -> Self { Self { $($field: d.$field,)* } }
        }
    };
}

mirror!(DetailDto <=> DetailParams {
    sharpen_amount, sharpen_radius, sharpen_detail, sharpen_masking,
    nr_luma, nr_luma_detail, nr_luma_contrast, nr_color, nr_color_detail, nr_color_smooth,
});
mirror!(OpticsDto <=> OpticsParams {
    ca_red, ca_blue, defringe_purple, defringe_green, distortion, vignette, vignette_midpoint,
});
mirror!(PerspectiveDto <=> PerspectiveParams {
    vertical, horizontal, aspect, scale, offset_x, offset_y,
});
mirror!(LocalSlidersDto <=> LocalSliders {
    exposure, contrast, highlights, shadows, whites, blacks, temp, tint, saturation, hue,
    texture, clarity, dehaze, sharpness, noise,
});

fn yes() -> bool {
    true
}

fn fifty() -> f32 {
    50.0
}

fn hundred() -> f32 {
    100.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PointColorDto {
    lab: [f32; 3],
    #[serde(default)]
    hue: f32,
    #[serde(default)]
    sat: f32,
    #[serde(default)]
    lum: f32,
    #[serde(default = "fifty")]
    range: f32,
    #[serde(default = "fifty")]
    falloff: f32,
}

impl From<&PointColor> for PointColorDto {
    fn from(p: &PointColor) -> Self {
        Self {
            lab: p.lab,
            hue: p.hue,
            sat: p.sat,
            lum: p.lum,
            range: p.range,
            falloff: p.falloff,
        }
    }
}

impl From<PointColorDto> for PointColor {
    fn from(p: PointColorDto) -> Self {
        Self {
            lab: p.lab,
            hue: p.hue,
            sat: p.sat,
            lum: p.lum,
            range: p.range,
            falloff: p.falloff,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum MaskOpDto {
    #[default]
    Add,
    Subtract,
    Intersect,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StrokeDto {
    points: Vec<[f32; 2]>,
    radius: f32,
    #[serde(default = "fifty")]
    feather: f32,
    #[serde(default = "hundred")]
    flow: f32,
    #[serde(default)]
    erase: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ShapeDto {
    Linear {
        from: [f32; 2],
        to: [f32; 2],
    },
    Radial {
        center: [f32; 2],
        radius: [f32; 2],
        #[serde(default)]
        angle_deg: f32,
        #[serde(default = "fifty")]
        feather: f32,
    },
    Brush {
        strokes: Vec<StrokeDto>,
    },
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

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ComponentDto {
    #[serde(default)]
    op: MaskOpDto,
    #[serde(default)]
    invert: bool,
    shape: ShapeDto,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MaskDto {
    name: String,
    #[serde(default = "yes")]
    enabled: bool,
    #[serde(default)]
    invert: bool,
    components: Vec<ComponentDto>,
    #[serde(default)]
    sliders: LocalSlidersDto,
    #[serde(default)]
    curve: Vec<[f32; 2]>,
}

impl From<&Mask> for MaskDto {
    fn from(m: &Mask) -> Self {
        Self {
            name: m.name.clone(),
            enabled: m.enabled,
            invert: m.invert,
            components: m
                .components
                .iter()
                .map(|c| ComponentDto {
                    op: match c.op {
                        MaskOp::Add => MaskOpDto::Add,
                        MaskOp::Subtract => MaskOpDto::Subtract,
                        MaskOp::Intersect => MaskOpDto::Intersect,
                    },
                    invert: c.invert,
                    shape: match &c.shape {
                        MaskShape::Linear { from, to } => ShapeDto::Linear {
                            from: *from,
                            to: *to,
                        },
                        MaskShape::Radial {
                            center,
                            radius,
                            angle_deg,
                            feather,
                        } => ShapeDto::Radial {
                            center: *center,
                            radius: *radius,
                            angle_deg: *angle_deg,
                            feather: *feather,
                        },
                        MaskShape::Brush { strokes } => ShapeDto::Brush {
                            strokes: strokes
                                .iter()
                                .map(|s| StrokeDto {
                                    points: s.points.clone(),
                                    radius: s.radius,
                                    feather: s.feather,
                                    flow: s.flow,
                                    erase: s.erase,
                                })
                                .collect(),
                        },
                        MaskShape::LumaRange { lo, hi, falloff } => ShapeDto::LumaRange {
                            lo: *lo,
                            hi: *hi,
                            falloff: *falloff,
                        },
                        MaskShape::ColorRange { lab, range } => ShapeDto::ColorRange {
                            lab: *lab,
                            range: *range,
                        },
                    },
                })
                .collect(),
            sliders: LocalSlidersDto::from(&m.sliders),
            curve: m.curve.iter().map(|p| [p.x, p.y]).collect(),
        }
    }
}

impl From<MaskDto> for Mask {
    fn from(d: MaskDto) -> Self {
        Self {
            name: d.name,
            enabled: d.enabled,
            invert: d.invert,
            components: d
                .components
                .into_iter()
                .map(|c| MaskComponent {
                    op: match c.op {
                        MaskOpDto::Add => MaskOp::Add,
                        MaskOpDto::Subtract => MaskOp::Subtract,
                        MaskOpDto::Intersect => MaskOp::Intersect,
                    },
                    invert: c.invert,
                    shape: match c.shape {
                        ShapeDto::Linear { from, to } => MaskShape::Linear { from, to },
                        ShapeDto::Radial {
                            center,
                            radius,
                            angle_deg,
                            feather,
                        } => MaskShape::Radial {
                            center,
                            radius,
                            angle_deg,
                            feather,
                        },
                        ShapeDto::Brush { strokes } => MaskShape::Brush {
                            strokes: strokes
                                .into_iter()
                                .map(|s| BrushStroke {
                                    points: s.points,
                                    radius: s.radius,
                                    feather: s.feather,
                                    flow: s.flow,
                                    erase: s.erase,
                                })
                                .collect(),
                        },
                        ShapeDto::LumaRange { lo, hi, falloff } => {
                            MaskShape::LumaRange { lo, hi, falloff }
                        }
                        ShapeDto::ColorRange { lab, range } => MaskShape::ColorRange { lab, range },
                    },
                })
                .collect(),
            sliders: d.sliders.into(),
            curve: d
                .curve
                .into_iter()
                .map(|[x, y]| CurvePoint::new(x, y))
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealDto {
    #[serde(default)]
    clone: bool,
    points: Vec<[f32; 2]>,
    offset: [f32; 2],
    radius: f32,
    #[serde(default = "fifty")]
    feather: f32,
    #[serde(default = "hundred")]
    opacity: f32,
}

impl From<&HealSpot> for HealDto {
    fn from(h: &HealSpot) -> Self {
        Self {
            clone: h.clone_mode,
            points: h.points.clone(),
            offset: h.offset,
            radius: h.radius,
            feather: h.feather,
            opacity: h.opacity,
        }
    }
}

impl From<HealDto> for HealSpot {
    fn from(d: HealDto) -> Self {
        Self {
            clone_mode: d.clone,
            points: d.points,
            offset: d.offset,
            radius: d.radius,
            feather: d.feather,
            opacity: d.opacity,
        }
    }
}
