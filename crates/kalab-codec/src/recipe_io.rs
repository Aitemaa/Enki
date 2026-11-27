//! JSON serialization and non-destructive storage I/O for `EditRecipe` and `.cube` LUT files.

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use kalab_core::lut::Lut3D;
use kalab_core::recipe::{
    AspectPreset, ColorParams, CropRect, EditRecipe, GeometryParams, HslBand, HslParams,
    LightParams, LutParams, LutPlacement,
};
use kalab_core::storage::{StoragePolicy, content_key, sidecar_path_for, user_store_recipe_path};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RecipeDto {
    version: u32,
    light: LightDto,
    color: ColorDto,
    #[serde(default)]
    hsl: HslDto,
    #[serde(default)]
    lut: LutDto,
    #[serde(default)]
    geometry: GeometryDto,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct LightDto {
    exposure: f32,
    contrast: f32,
    highlights: f32,
    shadows: f32,
    whites: f32,
    blacks: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ColorDto {
    temp: f32,
    tint: f32,
    vibrance: f32,
    saturation: f32,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
struct HslBandDto {
    hue: f32,
    saturation: f32,
    luminance: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct HslDto {
    bands: [HslBandDto; 8],
    bw_mix: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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
struct GeometryDto {
    crop: [f32; 4],
    aspect: String,
    straighten_deg: f32,
    rotate_90: u8,
    flip_h: bool,
    flip_v: bool,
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
        }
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
            version: 1,
            light: LightDto {
                exposure: r.light.exposure,
                contrast: r.light.contrast,
                highlights: r.light.highlights,
                shadows: r.light.shadows,
                whites: r.light.whites,
                blacks: r.light.blacks,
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
            lut: LutDto {
                name: r.lut.name.clone(),
                path: r.lut.path.clone(),
                intensity: r.lut.intensity,
                placement: match r.lut.placement {
                    LutPlacement::Profile => "profile".to_string(),
                    LutPlacement::Look => "look".to_string(),
                },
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
                }
                .to_string(),
                straighten_deg: r.geometry.straighten_deg,
                rotate_90: r.geometry.rotate_90,
                flip_h: r.geometry.flip_h,
                flip_v: r.geometry.flip_v,
            },
        }
    }
}

impl From<RecipeDto> for EditRecipe {
    fn from(d: RecipeDto) -> Self {
        let mut bands = [HslBand::default(); 8];
        for (dst, src) in bands.iter_mut().zip(d.hsl.bands.iter()) {
            *dst = HslBand {
                hue: src.hue,
                saturation: src.saturation,
                luminance: src.luminance,
            };
        }
        let mut recipe = EditRecipe {
            light: LightParams {
                exposure: d.light.exposure,
                contrast: d.light.contrast,
                highlights: d.light.highlights,
                shadows: d.light.shadows,
                whites: d.light.whites,
                blacks: d.light.blacks,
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
                    _ => AspectPreset::Original,
                },
                straighten_deg: d.geometry.straighten_deg,
                rotate_90: d.geometry.rotate_90,
                flip_h: d.geometry.flip_h,
                flip_v: d.geometry.flip_v,
            },
        };
        recipe.clamp_in_place();
        recipe
    }
}

/// Resolves Kalab's default per-user data directory (`%APPDATA%\kalab` or `$XDG_DATA_HOME/kalab`).
pub fn default_data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(appdata) = env::var_os("APPDATA") {
            return PathBuf::from(appdata).join("kalab");
        }
    }
    if let Some(xdg) = env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(xdg).join("kalab");
    }
    if let Some(home) = env::var_os("HOME") {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("kalab");
    }
    PathBuf::from(".kalab")
}

/// Serializes an `EditRecipe` to pretty JSON.
pub fn recipe_to_json(recipe: &EditRecipe) -> Result<String, String> {
    let dto = RecipeDto::from(recipe);
    serde_json::to_string_pretty(&dto).map_err(|e| format!("failed to serialize recipe: {e}"))
}

/// Deserializes an `EditRecipe` from JSON text.
pub fn recipe_from_json(json: &str) -> Result<EditRecipe, String> {
    let dto: RecipeDto =
        serde_json::from_str(json).map_err(|e| format!("failed to parse recipe JSON: {e}"))?;
    Ok(EditRecipe::from(dto))
}

/// Computes the recipe path for a photo under the selected storage policy.
pub fn resolve_recipe_path(photo: &Path, policy: StoragePolicy) -> io::Result<PathBuf> {
    match policy {
        StoragePolicy::Sidecar => Ok(sidecar_path_for(photo)),
        StoragePolicy::UserStore => {
            let meta = fs::metadata(photo)?;
            let bytes = read_head_bytes(photo, 65_536)?;
            let key = content_key(meta.len(), &bytes);
            Ok(user_store_recipe_path(&default_data_dir(), &key))
        }
    }
}

/// Loads a saved edit recipe for a photo if one exists (checks sidecar first, then user store).
pub fn load_recipe_for_photo(photo: &Path) -> Option<EditRecipe> {
    let sidecar = sidecar_path_for(photo);
    if let Ok(text) = fs::read_to_string(&sidecar)
        && let Ok(recipe) = recipe_from_json(&text)
    {
        return Some(recipe);
    }
    if let Ok(path) = resolve_recipe_path(photo, StoragePolicy::UserStore)
        && let Ok(text) = fs::read_to_string(&path)
        && let Ok(recipe) = recipe_from_json(&text)
    {
        return Some(recipe);
    }
    None
}

/// Persists an `EditRecipe` according to `policy` (creates parent directories automatically).
pub fn save_recipe_for_photo(
    photo: &Path,
    recipe: &EditRecipe,
    policy: StoragePolicy,
) -> Result<PathBuf, String> {
    let target = resolve_recipe_path(photo, policy)
        .map_err(|e| format!("cannot resolve recipe path: {e}"))?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("cannot create recipe directory: {e}"))?;
    }
    let json = recipe_to_json(recipe)?;
    fs::write(&target, json).map_err(|e| format!("cannot write recipe: {e}"))?;
    Ok(target)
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

fn read_head_bytes(path: &Path, max_len: usize) -> io::Result<Vec<u8>> {
    use std::io::Read;
    let mut f = fs::File::open(path)?;
    let mut buf = vec![0u8; max_len];
    let n = f.read(&mut buf)?;
    buf.truncate(n);
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kalab_core::recipe::HslChannel;

    #[test]
    fn recipe_json_round_trip() {
        let mut r = EditRecipe::default();
        r.light.exposure = 0.65;
        r.light.highlights = -35.0;
        r.color.temp = 18.0;
        r.hsl.bands[HslChannel::Aqua.index()].hue = -24.0;
        r.hsl.bands[HslChannel::Orange.index()].luminance = 15.0;
        r.lut.name = Some("Kodak Warm".to_string());
        r.lut.intensity = 85.0;
        r.lut.placement = LutPlacement::Profile;

        let json = recipe_to_json(&r).expect("serialize");
        let parsed = recipe_from_json(&json).expect("deserialize");
        assert_eq!(r, parsed);
    }
}
