//! JSON serialization and non-destructive storage I/O for `EditRecipe`, `PhotoEditRecord`,
//! user presets (`.enki-preset.json`), and `.cube` LUT files.

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use enki_core::curve::{CurvePoint, ParametricCurve, ToneCurveParams, default_curve_points};
use enki_core::lut::Lut3D;
use enki_core::preset::{Preset, slugify_preset_name};
use enki_core::recipe::{
    AspectPreset, ColorGradingParams, ColorParams, ColorWheel, CopyMask, CropRect, EditRecipe,
    EffectsParams, GeometryParams, HslBand, HslParams, LightParams, LutParams, LutPlacement,
    NamedVersion,
};
use enki_core::storage::{StoragePolicy, content_key, sidecar_path_for, user_store_recipe_path};
use serde::{Deserialize, Serialize};

use crate::local_dto::{DetailDto, HealDto, MaskDto, OpticsDto, PerspectiveDto, PointColorDto};

/// Full per-photo non-destructive persistence record (recipe + curation metadata + named versions).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PhotoEditRecord {
    pub recipe: EditRecipe,
    /// Star rating `0..=5`.
    pub rating: u8,
    /// Curation flag: `-1` Reject, `0` None, `1` Pick.
    pub flag: i8,
    /// Named snapshots saved in the Versions panel.
    pub versions: Vec<NamedVersion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RecipeDto {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    light: LightDto,
    #[serde(default)]
    curves: ToneCurveDto,
    #[serde(default)]
    color: ColorDto,
    #[serde(default)]
    hsl: HslDto,
    #[serde(default)]
    grading: ColorGradingDto,
    #[serde(default)]
    lut: LutDto,
    #[serde(default)]
    effects: EffectsDto,
    #[serde(default)]
    geometry: GeometryDto,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    point_colors: Vec<PointColorDto>,
    #[serde(default)]
    detail: DetailDto,
    #[serde(default)]
    optics: OpticsDto,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    masks: Vec<MaskDto>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    heals: Vec<HealDto>,
    #[serde(default)]
    rating: u8,
    #[serde(default)]
    flag: i8,
    #[serde(default)]
    versions: Vec<VersionDto>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct LightDto {
    exposure: f32,
    contrast: f32,
    highlights: f32,
    shadows: f32,
    whites: f32,
    blacks: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ParametricCurveDto {
    #[serde(default)]
    highlights: f32,
    #[serde(default)]
    lights: f32,
    #[serde(default)]
    darks: f32,
    #[serde(default)]
    shadows: f32,
    #[serde(default = "default_splits")]
    splits: [f32; 3],
}

fn default_splits() -> [f32; 3] {
    [0.25, 0.50, 0.75]
}

impl Default for ParametricCurveDto {
    fn default() -> Self {
        Self {
            highlights: 0.0,
            lights: 0.0,
            darks: 0.0,
            shadows: 0.0,
            splits: default_splits(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ToneCurveDto {
    #[serde(default)]
    parametric: ParametricCurveDto,
    #[serde(default = "default_curve_dto_pts")]
    master: Vec<[f32; 2]>,
    #[serde(default = "default_curve_dto_pts")]
    red: Vec<[f32; 2]>,
    #[serde(default = "default_curve_dto_pts")]
    green: Vec<[f32; 2]>,
    #[serde(default = "default_curve_dto_pts")]
    blue: Vec<[f32; 2]>,
}

fn default_curve_dto_pts() -> Vec<[f32; 2]> {
    vec![[0.0, 0.0], [1.0, 1.0]]
}

impl Default for ToneCurveDto {
    fn default() -> Self {
        Self {
            parametric: ParametricCurveDto::default(),
            master: default_curve_dto_pts(),
            red: default_curve_dto_pts(),
            green: default_curve_dto_pts(),
            blue: default_curve_dto_pts(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct ColorDto {
    temp: f32,
    tint: f32,
    vibrance: f32,
    saturation: f32,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default)]
struct HslBandDto {
    hue: f32,
    saturation: f32,
    luminance: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct HslDto {
    bands: [HslBandDto; 8],
    bw_mix: bool,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default)]
struct ColorWheelDto {
    hue: f32,
    sat: f32,
    lum: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ColorGradingDto {
    #[serde(default)]
    shadows: ColorWheelDto,
    #[serde(default)]
    midtones: ColorWheelDto,
    #[serde(default)]
    highlights: ColorWheelDto,
    #[serde(default)]
    global: ColorWheelDto,
    #[serde(default = "default_fifty")]
    blending: f32,
    #[serde(default)]
    balance: f32,
}

fn default_fifty() -> f32 {
    50.0
}

fn default_twenty_five() -> f32 {
    25.0
}

impl Default for ColorGradingDto {
    fn default() -> Self {
        Self {
            shadows: ColorWheelDto::default(),
            midtones: ColorWheelDto::default(),
            highlights: ColorWheelDto::default(),
            global: ColorWheelDto::default(),
            blending: 50.0,
            balance: 0.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct LutDto {
    name: Option<String>,
    path: Option<String>,
    intensity: f32,
    placement: String,
}

impl Default for LutDto {
    fn default() -> Self {
        Self {
            name: None,
            path: None,
            intensity: 100.0,
            placement: "look".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EffectsDto {
    #[serde(default)]
    texture: f32,
    #[serde(default)]
    clarity: f32,
    #[serde(default)]
    dehaze: f32,
    #[serde(default)]
    vignette_amount: f32,
    #[serde(default = "default_fifty")]
    vignette_midpoint: f32,
    #[serde(default)]
    vignette_roundness: f32,
    #[serde(default = "default_fifty")]
    vignette_feather: f32,
    #[serde(default)]
    vignette_highlights: f32,
    #[serde(default)]
    grain_amount: f32,
    #[serde(default = "default_twenty_five")]
    grain_size: f32,
    #[serde(default = "default_fifty")]
    grain_roughness: f32,
}

impl Default for EffectsDto {
    fn default() -> Self {
        Self {
            texture: 0.0,
            clarity: 0.0,
            dehaze: 0.0,
            vignette_amount: 0.0,
            vignette_midpoint: 50.0,
            vignette_roundness: 0.0,
            vignette_feather: 50.0,
            vignette_highlights: 0.0,
            grain_amount: 0.0,
            grain_size: 25.0,
            grain_roughness: 50.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct GeometryDto {
    crop: [f32; 4],
    aspect: String,
    straighten_deg: f32,
    rotate_90: u8,
    flip_h: bool,
    flip_v: bool,
    perspective: PerspectiveDto,
}

impl Default for GeometryDto {
    fn default() -> Self {
        Self {
            crop: [0.0, 0.0, 1.0, 1.0],
            aspect: "original".to_string(),
            straighten_deg: 0.0,
            rotate_90: 0,
            flip_h: false,
            flip_v: false,
            perspective: PerspectiveDto::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct VersionDto {
    name: String,
    #[serde(default)]
    created_unix: u64,
    recipe: Box<RecipeDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CopyMaskDto {
    #[serde(default = "default_true")]
    light: bool,
    #[serde(default = "default_true")]
    curves: bool,
    #[serde(default = "default_true")]
    color: bool,
    #[serde(default = "default_true")]
    hsl: bool,
    #[serde(default = "default_true")]
    grading: bool,
    #[serde(default = "default_true")]
    lut: bool,
    #[serde(default = "default_true")]
    effects: bool,
    #[serde(default = "default_true")]
    detail: bool,
    #[serde(default = "default_true")]
    optics: bool,
    #[serde(default)]
    masks: bool,
    #[serde(default)]
    heals: bool,
    #[serde(default)]
    geometry: bool,
}

fn default_true() -> bool {
    true
}

impl Default for CopyMaskDto {
    fn default() -> Self {
        Self {
            light: true,
            curves: true,
            color: true,
            hsl: true,
            grading: true,
            lut: true,
            effects: true,
            detail: true,
            optics: true,
            masks: false,
            heals: false,
            geometry: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PresetDto {
    version: u32,
    id: String,
    name: String,
    #[serde(default = "default_user_category")]
    category: String,
    #[serde(default = "default_swatch")]
    swatch_rgb: [u8; 3],
    #[serde(default)]
    mask: CopyMaskDto,
    recipe: RecipeDto,
}

fn default_user_category() -> String {
    "User".to_string()
}

fn default_swatch() -> [u8; 3] {
    [0xE8, 0x26, 0x2D]
}

fn pts_to_dto(pts: &[CurvePoint]) -> Vec<[f32; 2]> {
    pts.iter().map(|p| [p.x, p.y]).collect()
}

fn dto_to_pts(pts: Vec<[f32; 2]>) -> Vec<CurvePoint> {
    if pts.len() < 2 {
        default_curve_points()
    } else {
        pts.into_iter()
            .map(|[x, y]| CurvePoint::new(x, y))
            .collect()
    }
}

impl From<&EditRecipe> for RecipeDto {
    fn from(r: &EditRecipe) -> Self {
        let mut bands = [HslBandDto::default(); 8];
        for (dst, src) in bands.iter_mut().zip(r.hsl.bands.iter()) {
            *dst = HslBandDto {
                hue: src.hue,
                saturation: src.saturation,
                luminance: src.luminance,
            };
        }
        Self {
            version: 3,
            light: LightDto {
                exposure: r.light.exposure,
                contrast: r.light.contrast,
                highlights: r.light.highlights,
                shadows: r.light.shadows,
                whites: r.light.whites,
                blacks: r.light.blacks,
            },
            curves: ToneCurveDto {
                parametric: ParametricCurveDto {
                    highlights: r.curves.parametric.highlights,
                    lights: r.curves.parametric.lights,
                    darks: r.curves.parametric.darks,
                    shadows: r.curves.parametric.shadows,
                    splits: r.curves.parametric.splits,
                },
                master: pts_to_dto(&r.curves.master),
                red: pts_to_dto(&r.curves.red),
                green: pts_to_dto(&r.curves.green),
                blue: pts_to_dto(&r.curves.blue),
            },
            color: ColorDto {
                temp: r.color.temp,
                tint: r.color.tint,
                vibrance: r.color.vibrance,
                saturation: r.color.saturation,
            },
            hsl: HslDto {
                bands,
                bw_mix: r.hsl.bw_mix,
            },
            grading: ColorGradingDto {
                shadows: ColorWheelDto {
                    hue: r.grading.shadows.hue,
                    sat: r.grading.shadows.sat,
                    lum: r.grading.shadows.lum,
                },
                midtones: ColorWheelDto {
                    hue: r.grading.midtones.hue,
                    sat: r.grading.midtones.sat,
                    lum: r.grading.midtones.lum,
                },
                highlights: ColorWheelDto {
                    hue: r.grading.highlights.hue,
                    sat: r.grading.highlights.sat,
                    lum: r.grading.highlights.lum,
                },
                global: ColorWheelDto {
                    hue: r.grading.global.hue,
                    sat: r.grading.global.sat,
                    lum: r.grading.global.lum,
                },
                blending: r.grading.blending,
                balance: r.grading.balance,
            },
            lut: LutDto {
                name: r.lut.name.clone(),
                path: r.lut.path.clone(),
                intensity: r.lut.intensity,
                placement: match r.lut.placement {
                    LutPlacement::Profile => "profile".to_string(),
                    LutPlacement::Look => "look".to_string(),
                },
            },
            effects: EffectsDto {
                texture: r.effects.texture,
                clarity: r.effects.clarity,
                dehaze: r.effects.dehaze,
                vignette_amount: r.effects.vignette_amount,
                vignette_midpoint: r.effects.vignette_midpoint,
                vignette_roundness: r.effects.vignette_roundness,
                vignette_feather: r.effects.vignette_feather,
                vignette_highlights: r.effects.vignette_highlights,
                grain_amount: r.effects.grain_amount,
                grain_size: r.effects.grain_size,
                grain_roughness: r.effects.grain_roughness,
            },
            geometry: GeometryDto {
                crop: [
                    r.geometry.crop.x,
                    r.geometry.crop.y,
                    r.geometry.crop.w,
                    r.geometry.crop.h,
                ],
                aspect: match r.geometry.aspect_preset {
                    AspectPreset::Original => "original",
                    AspectPreset::Free => "free",
                    AspectPreset::Square1x1 => "1:1",
                    AspectPreset::Portrait4x5 => "4:5",
                    AspectPreset::Classic3x2 => "3:2",
                    AspectPreset::Wide16x9 => "16:9",
                    AspectPreset::Portrait2x3 => "2:3",
                    AspectPreset::Classic4x3 => "4:3",
                    AspectPreset::Tall9x16 => "9:16",
                }
                .to_string(),
                straighten_deg: r.geometry.straighten_deg,
                rotate_90: r.geometry.rotate_90,
                flip_h: r.geometry.flip_h,
                flip_v: r.geometry.flip_v,
                perspective: (&r.geometry.perspective).into(),
            },
            point_colors: r.point_colors.iter().map(Into::into).collect(),
            detail: (&r.detail).into(),
            optics: (&r.optics).into(),
            masks: r.masks.iter().map(Into::into).collect(),
            heals: r.heals.iter().map(Into::into).collect(),
            rating: 0,
            flag: 0,
            versions: Vec::new(),
        }
    }
}

impl From<RecipeDto> for EditRecipe {
    fn from(d: RecipeDto) -> Self {
        let mut recipe = d.unclamped();
        recipe.clamp_in_place();
        recipe
    }
}

impl RecipeDto {
    fn unclamped(self) -> EditRecipe {
        let d = self;
        let mut bands = [HslBand::default(); 8];
        for (dst, src) in bands.iter_mut().zip(d.hsl.bands.iter()) {
            *dst = HslBand {
                hue: src.hue,
                saturation: src.saturation,
                luminance: src.luminance,
            };
        }
        EditRecipe {
            light: LightParams {
                exposure: d.light.exposure,
                contrast: d.light.contrast,
                highlights: d.light.highlights,
                shadows: d.light.shadows,
                whites: d.light.whites,
                blacks: d.light.blacks,
            },
            curves: ToneCurveParams {
                parametric: ParametricCurve {
                    highlights: d.curves.parametric.highlights,
                    lights: d.curves.parametric.lights,
                    darks: d.curves.parametric.darks,
                    shadows: d.curves.parametric.shadows,
                    splits: d.curves.parametric.splits,
                },
                master: dto_to_pts(d.curves.master),
                red: dto_to_pts(d.curves.red),
                green: dto_to_pts(d.curves.green),
                blue: dto_to_pts(d.curves.blue),
            },
            color: ColorParams {
                temp: d.color.temp,
                tint: d.color.tint,
                vibrance: d.color.vibrance,
                saturation: d.color.saturation,
            },
            hsl: HslParams {
                bands,
                bw_mix: d.hsl.bw_mix,
            },
            grading: ColorGradingParams {
                shadows: ColorWheel::new(
                    d.grading.shadows.hue,
                    d.grading.shadows.sat,
                    d.grading.shadows.lum,
                ),
                midtones: ColorWheel::new(
                    d.grading.midtones.hue,
                    d.grading.midtones.sat,
                    d.grading.midtones.lum,
                ),
                highlights: ColorWheel::new(
                    d.grading.highlights.hue,
                    d.grading.highlights.sat,
                    d.grading.highlights.lum,
                ),
                global: ColorWheel::new(
                    d.grading.global.hue,
                    d.grading.global.sat,
                    d.grading.global.lum,
                ),
                blending: d.grading.blending,
                balance: d.grading.balance,
            },
            lut: LutParams {
                name: d.lut.name,
                path: d.lut.path,
                intensity: d.lut.intensity,
                placement: if d.lut.placement.eq_ignore_ascii_case("profile") {
                    LutPlacement::Profile
                } else {
                    LutPlacement::Look
                },
            },
            effects: EffectsParams {
                texture: d.effects.texture,
                clarity: d.effects.clarity,
                dehaze: d.effects.dehaze,
                vignette_amount: d.effects.vignette_amount,
                vignette_midpoint: d.effects.vignette_midpoint,
                vignette_roundness: d.effects.vignette_roundness,
                vignette_feather: d.effects.vignette_feather,
                vignette_highlights: d.effects.vignette_highlights,
                grain_amount: d.effects.grain_amount,
                grain_size: d.effects.grain_size,
                grain_roughness: d.effects.grain_roughness,
            },
            geometry: GeometryParams {
                crop: CropRect {
                    x: d.geometry.crop[0],
                    y: d.geometry.crop[1],
                    w: d.geometry.crop[2],
                    h: d.geometry.crop[3],
                },
                aspect_preset: match d.geometry.aspect.as_str() {
                    "free" => AspectPreset::Free,
                    "1:1" => AspectPreset::Square1x1,
                    "4:5" => AspectPreset::Portrait4x5,
                    "3:2" => AspectPreset::Classic3x2,
                    "16:9" => AspectPreset::Wide16x9,
                    "2:3" => AspectPreset::Portrait2x3,
                    "4:3" => AspectPreset::Classic4x3,
                    "9:16" => AspectPreset::Tall9x16,
                    _ => AspectPreset::Original,
                },
                straighten_deg: d.geometry.straighten_deg,
                rotate_90: d.geometry.rotate_90,
                flip_h: d.geometry.flip_h,
                flip_v: d.geometry.flip_v,
                perspective: d.geometry.perspective.into(),
            },
            point_colors: d.point_colors.into_iter().map(Into::into).collect(),
            detail: d.detail.into(),
            optics: d.optics.into(),
            masks: d.masks.into_iter().map(Into::into).collect(),
            heals: d.heals.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<&PhotoEditRecord> for RecipeDto {
    fn from(rec: &PhotoEditRecord) -> Self {
        let mut dto = RecipeDto::from(&rec.recipe);
        dto.rating = rec.rating.min(5);
        dto.flag = rec.flag.clamp(-1, 1);
        dto.versions = rec
            .versions
            .iter()
            .map(|v| VersionDto {
                name: v.name.clone(),
                created_unix: v.created_unix,
                recipe: Box::new(RecipeDto::from(&v.recipe)),
            })
            .collect();
        dto
    }
}

impl From<RecipeDto> for PhotoEditRecord {
    fn from(mut d: RecipeDto) -> Self {
        let rating = d.rating.min(5);
        let flag = d.flag.clamp(-1, 1);
        let versions = std::mem::take(&mut d.versions)
            .into_iter()
            .map(|v| NamedVersion {
                name: v.name,
                created_unix: v.created_unix,
                recipe: EditRecipe::from(*v.recipe),
            })
            .collect();
        Self {
            recipe: EditRecipe::from(d),
            rating,
            flag,
            versions,
        }
    }
}

/// Resolves Enki Darkroom's default per-user data directory (`%APPDATA%\enki` or `$XDG_DATA_HOME/enki`).
pub fn default_data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(appdata) = env::var_os("APPDATA") {
            return PathBuf::from(appdata).join("enki");
        }
    }
    if let Some(xdg) = env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(xdg).join("enki");
    }
    if let Some(home) = env::var_os("HOME") {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("enki");
    }
    PathBuf::from(".enki")
}

/// User preset directory (`<data_dir>/presets`).
pub fn presets_dir() -> PathBuf {
    default_data_dir().join("presets")
}

/// Serializes an `EditRecipe` to pretty JSON (v3 schema).
pub fn recipe_to_json(recipe: &EditRecipe) -> Result<String, String> {
    let dto = RecipeDto::from(recipe);
    serde_json::to_string_pretty(&dto).map_err(|e| format!("failed to serialize recipe: {e}"))
}

/// Deserializes an `EditRecipe` from JSON text (older schema versions load with defaults).
pub fn recipe_from_json(json: &str) -> Result<EditRecipe, String> {
    let dto: RecipeDto =
        serde_json::from_str(json).map_err(|e| format!("failed to parse recipe JSON: {e}"))?;
    Ok(EditRecipe::from(dto))
}

/// Like [`recipe_from_json`], for callers that convert coordinates before clamping.
pub fn recipe_from_json_unclamped(json: &str) -> Result<EditRecipe, String> {
    let dto: RecipeDto =
        serde_json::from_str(json).map_err(|e| format!("failed to parse recipe JSON: {e}"))?;
    Ok(dto.unclamped())
}

/// Serializes a full `PhotoEditRecord` (recipe + rating/flag + named versions) to pretty JSON.
pub fn photo_record_to_json(record: &PhotoEditRecord) -> Result<String, String> {
    let dto = RecipeDto::from(record);
    serde_json::to_string_pretty(&dto).map_err(|e| format!("failed to serialize photo record: {e}"))
}

/// Deserializes a full `PhotoEditRecord` from JSON text (backwards-compatible with v1 recipes).
pub fn photo_record_from_json(json: &str) -> Result<PhotoEditRecord, String> {
    let dto: RecipeDto = serde_json::from_str(json)
        .map_err(|e| format!("failed to parse photo record JSON: {e}"))?;
    Ok(PhotoEditRecord::from(dto))
}

/// Serializes a `Preset` to `.enki-preset.json` text.
pub fn preset_to_json(preset: &Preset) -> Result<String, String> {
    let dto = PresetDto {
        version: 3,
        id: preset.id.clone(),
        name: preset.name.clone(),
        category: preset.category.clone(),
        swatch_rgb: preset.swatch_rgb,
        mask: CopyMaskDto {
            light: preset.mask.light,
            curves: preset.mask.curves,
            color: preset.mask.color,
            hsl: preset.mask.hsl,
            grading: preset.mask.grading,
            lut: preset.mask.lut,
            effects: preset.mask.effects,
            detail: preset.mask.detail,
            optics: preset.mask.optics,
            masks: preset.mask.masks,
            heals: preset.mask.heals,
            geometry: preset.mask.geometry,
        },
        recipe: RecipeDto::from(&preset.recipe),
    };
    serde_json::to_string_pretty(&dto).map_err(|e| format!("failed to serialize preset: {e}"))
}

/// Deserializes a `Preset` from `.enki-preset.json` text.
pub fn preset_from_json(json: &str) -> Result<Preset, String> {
    let dto: PresetDto =
        serde_json::from_str(json).map_err(|e| format!("failed to parse preset JSON: {e}"))?;
    Ok(Preset {
        id: dto.id,
        name: dto.name,
        category: dto.category,
        recipe: EditRecipe::from(dto.recipe),
        mask: CopyMask {
            light: dto.mask.light,
            curves: dto.mask.curves,
            color: dto.mask.color,
            hsl: dto.mask.hsl,
            grading: dto.mask.grading,
            lut: dto.mask.lut,
            effects: dto.mask.effects,
            detail: dto.mask.detail,
            optics: dto.mask.optics,
            masks: dto.mask.masks,
            heals: dto.mask.heals,
            geometry: dto.mask.geometry,
        },
        builtin: false,
        swatch_rgb: dto.swatch_rgb,
    })
}

/// Loads all saved user presets from `<data_dir>/presets/*.enki-preset.json`.
pub fn list_user_presets() -> Vec<Preset> {
    let dir = presets_dir();
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut presets = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(".enki-preset.json"))
            && let Ok(text) = fs::read_to_string(&path)
            && let Ok(preset) = preset_from_json(&text)
        {
            presets.push(preset);
        }
    }
    presets.sort_by_key(|a| a.name.to_lowercase());
    presets
}

/// Saves a user preset into `<data_dir>/presets/<slug>.enki-preset.json`.
pub fn save_user_preset(preset: &Preset) -> Result<PathBuf, String> {
    let dir = presets_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create presets dir: {e}"))?;
    let slug = slugify_preset_name(&preset.id);
    let path = dir.join(format!("{slug}.enki-preset.json"));
    let json = preset_to_json(preset)?;
    write_atomic(&path, json.as_bytes())
        .map_err(|e| format!("cannot write preset '{}': {e}", path.display()))?;
    Ok(path)
}

/// Deletes a user preset by its id/slug from `<data_dir>/presets/`.
pub fn delete_user_preset(id: &str) -> Result<(), String> {
    let slug = slugify_preset_name(id);
    let path = presets_dir().join(format!("{slug}.enki-preset.json"));
    if path.exists() {
        fs::remove_file(&path)
            .map_err(|e| format!("cannot delete preset '{}': {e}", path.display()))?;
    }
    Ok(())
}

/// Computes the recipe path for a photo under the selected storage policy.
pub fn resolve_recipe_path(photo: &Path, policy: StoragePolicy) -> io::Result<PathBuf> {
    match policy {
        StoragePolicy::Sidecar => Ok(sidecar_path_for(photo)),
        StoragePolicy::UserStore => {
            let (len, bytes) = read_key_bytes(photo, true)?;
            let key = content_key(len, &bytes);
            Ok(user_store_recipe_path(&default_data_dir(), &key))
        }
    }
}

/// Path used before keys covered the middle and end of the file; still read so old edits survive.
fn legacy_recipe_path(photo: &Path) -> io::Result<PathBuf> {
    let (len, bytes) = read_key_bytes(photo, false)?;
    let key = content_key(len, &bytes);
    Ok(user_store_recipe_path(&default_data_dir(), &key))
}

/// Loads a full saved `PhotoEditRecord` for a photo if one exists (newest of sidecar and user store).
pub fn load_photo_record(photo: &Path) -> Option<PhotoEditRecord> {
    let read = |path: PathBuf| {
        let text = fs::read_to_string(&path).ok()?;
        let record = photo_record_from_json(&text).ok()?;
        let modified = fs::metadata(&path).and_then(|m| m.modified()).ok();
        Some((modified, record))
    };
    let sidecar = read(sidecar_path_for(photo));
    let store = resolve_recipe_path(photo, StoragePolicy::UserStore)
        .ok()
        .and_then(read)
        .or_else(|| legacy_recipe_path(photo).ok().and_then(read));
    match (sidecar, store) {
        (Some(a), Some(b)) => Some(if b.0 > a.0 { b.1 } else { a.1 }),
        (a, b) => a.or(b).map(|(_, r)| r),
    }
}

/// When a photo's saved edits last changed on disk, in either storage location.
pub fn record_stamp(photo: &Path) -> Option<SystemTime> {
    let modified = |p: PathBuf| fs::metadata(p).and_then(|m| m.modified()).ok();
    let store = resolve_recipe_path(photo, StoragePolicy::UserStore).ok();
    modified(sidecar_path_for(photo)).max(store.and_then(modified))
}

/// Persists a full `PhotoEditRecord` according to `policy`.
pub fn save_photo_record(
    photo: &Path,
    record: &PhotoEditRecord,
    policy: StoragePolicy,
) -> Result<PathBuf, String> {
    let target = resolve_recipe_path(photo, policy)
        .map_err(|e| format!("cannot resolve recipe path: {e}"))?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("cannot create recipe directory: {e}"))?;
    }
    let json = photo_record_to_json(record)?;
    write_atomic(&target, json.as_bytes()).map_err(|e| format!("cannot write recipe: {e}"))?;
    Ok(target)
}

/// Loads a saved edit recipe for a photo if one exists (checks sidecar first, then user store).
pub fn load_recipe_for_photo(photo: &Path) -> Option<EditRecipe> {
    load_photo_record(photo).map(|r| r.recipe)
}

/// Persists an `EditRecipe` according to `policy` (preserves existing curation metadata if present).
pub fn save_recipe_for_photo(
    photo: &Path,
    recipe: &EditRecipe,
    policy: StoragePolicy,
) -> Result<PathBuf, String> {
    let mut record = load_photo_record(photo).unwrap_or_default();
    record.recipe = recipe.clone();
    save_photo_record(photo, &record, policy)
}

/// Loads a `.cube` 3D LUT file from disk.
pub fn load_cube_lut(path: &Path) -> Result<Lut3D, String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("cannot read LUT '{}': {e}", path.display()))?;
    Lut3D::parse_cube(&text).map_err(|e| format!("invalid .cube LUT '{}': {e}", path.display()))
}

/// Saves a `.cube` 3D LUT file to disk.
pub fn save_cube_lut(path: &Path, lut: &Lut3D) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| format!("cannot create LUT dir: {e}"))?;
    }
    fs::write(path, lut.to_cube_string())
        .map_err(|e| format!("cannot write LUT '{}': {e}", path.display()))
}

/// Writes through a temporary sibling so a crash or full disk never truncates the previous file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.tmp", std::process::id()));
    let tmp = path.with_file_name(name);
    let result = fs::File::create(&tmp)
        .and_then(|mut f| f.write_all(bytes).and_then(|()| f.sync_all()))
        .and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

const KEY_CHUNK: usize = 65_536;

fn read_key_bytes(path: &Path, whole_span: bool) -> io::Result<(u64, Vec<u8>)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = fs::File::open(path)?;
    let len = f.metadata()?.len();
    let chunk = KEY_CHUNK as u64;
    let mut buf = Vec::with_capacity(KEY_CHUNK * 3);
    f.by_ref().take(chunk).read_to_end(&mut buf)?;
    if whole_span && len > chunk {
        for pos in [len / 2, len.saturating_sub(chunk)] {
            f.seek(SeekFrom::Start(pos))?;
            f.by_ref().take(chunk).read_to_end(&mut buf)?;
        }
    }
    Ok((len, buf))
}

#[cfg(test)]
mod tests {
    use super::*;
    use enki_core::curve::CurveChannel;
    use enki_core::preset::builtin_presets;
    use enki_core::recipe::HslChannel;

    #[test]
    fn recipe_v2_json_round_trip() {
        let mut r = EditRecipe::default();
        r.light.exposure = 0.65;
        r.light.highlights = -35.0;
        r.curves.parametric.lights = 18.0;
        r.curves.insert_point(CurveChannel::Master, 0.25, 0.19);
        r.curves.insert_point(CurveChannel::Red, 0.5, 0.56);
        r.color.temp = 18.0;
        r.hsl.bands[HslChannel::Aqua.index()].hue = -24.0;
        r.hsl.bands[HslChannel::Orange.index()].luminance = 15.0;
        r.grading.shadows = ColorWheel::new(210.0, 28.0, -8.0);
        r.grading.highlights = ColorWheel::new(40.0, 20.0, 6.0);
        r.grading.blending = 64.0;
        r.grading.balance = -12.0;
        r.lut.name = Some("Kodak Warm".to_string());
        r.lut.intensity = 85.0;
        r.lut.placement = LutPlacement::Profile;
        r.effects.vignette_amount = -24.0;
        r.effects.grain_amount = 18.0;

        let mut ver = r.clone();
        ver.light.exposure = 0.0;
        let rec = PhotoEditRecord {
            recipe: r,
            rating: 4,
            flag: 1,
            versions: vec![NamedVersion {
                name: "Clean Base".to_string(),
                created_unix: 1_700_000_000,
                recipe: ver,
            }],
        };

        let json = photo_record_to_json(&rec).expect("serialize");
        let parsed = photo_record_from_json(&json).expect("deserialize");
        assert_eq!(rec, parsed);
    }

    #[test]
    fn local_edits_round_trip() {
        use enki_core::local::{BrushStroke, HealSpot, Mask, MaskComponent, MaskKind, MaskOp};
        use enki_core::local::{MaskShape, PointColor};
        let mut r = EditRecipe::default();
        r.effects.clarity = 22.0;
        r.detail.sharpen_amount = 60.0;
        r.optics.ca_red = -12.0;
        r.geometry.perspective.vertical = 18.0;
        r.geometry.aspect_preset = AspectPreset::Portrait2x3;
        r.point_colors.push(PointColor::new([0.6, 0.1, -0.05]));
        for kind in MaskKind::ALL {
            r.masks.push(Mask::new(
                kind.label().into(),
                kind.default_shape([1.0, 0.66]),
            ));
        }
        r.masks[2].components.push(MaskComponent {
            op: MaskOp::Subtract,
            invert: true,
            shape: MaskShape::Brush {
                strokes: vec![BrushStroke {
                    points: vec![[0.1, 0.2], [0.3, 0.4]],
                    radius: 0.05,
                    feather: 40.0,
                    flow: 80.0,
                    erase: true,
                }],
            },
        });
        r.masks[0].sliders.exposure = 1.25;
        r.heals.push(HealSpot {
            clone_mode: true,
            points: vec![[0.5, 0.5]],
            offset: [0.1, -0.1],
            radius: 0.03,
            feather: 20.0,
            opacity: 90.0,
        });
        let json = recipe_to_json(&r).expect("serialize");
        assert_eq!(recipe_from_json(&json).expect("parse"), r);
    }

    #[test]
    fn atomic_write_replaces_and_leaves_no_temp_file() {
        let dir = env::temp_dir().join(format!("enki-atomic-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.json");
        write_atomic(&path, b"one").unwrap();
        write_atomic(&path, b"two").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"two");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn key_bytes_see_changes_past_the_header() {
        let path = env::temp_dir().join(format!("enki-key-{}", std::process::id()));
        let mut data = vec![0u8; 400_000];
        fs::write(&path, &data).unwrap();
        let (len, a) = read_key_bytes(&path, true).unwrap();
        data[399_990] = 9;
        fs::write(&path, &data).unwrap();
        let (_, b) = read_key_bytes(&path, true).unwrap();
        fs::remove_file(&path).unwrap();
        assert_ne!(content_key(len, &a), content_key(len, &b));
    }

    #[test]
    fn recipe_v1_json_still_loads_cleanly() {
        let v1_json = r#"{
            "version": 1,
            "light": { "exposure": 0.5, "contrast": 10.0, "highlights": -20.0, "shadows": 15.0, "whites": 0.0, "blacks": 0.0 },
            "color": { "temp": 8.0, "tint": -2.0, "vibrance": 12.0, "saturation": 0.0 }
        }"#;
        let rec = photo_record_from_json(v1_json).expect("v1 parse");
        assert_eq!(rec.recipe.light.exposure, 0.5);
        assert!(rec.recipe.curves.is_identity());
        assert!(rec.recipe.grading.is_identity());
        assert!(rec.recipe.effects.is_identity());
        assert_eq!(rec.rating, 0);
        assert_eq!(rec.flag, 0);
    }

    #[test]
    fn preset_json_round_trip() {
        let mut preset = builtin_presets().remove(0);
        preset.builtin = false;
        let json = preset_to_json(&preset).expect("serialize preset");
        let parsed = preset_from_json(&json).expect("deserialize preset");
        assert_eq!(preset, parsed);
    }
}
