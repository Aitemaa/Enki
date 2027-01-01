//! What each agent tool does.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use enki_codec::config::Config;
use enki_codec::recipe_io::{
    PhotoEditRecord, list_user_presets, load_photo_record, save_photo_record, save_user_preset,
};
use enki_codec::{
    ExportFormat, ExportOptions, INCOMPLETE, ImageMetadata, decode_image, downsample_rgb8,
    encode_jpeg, list_sibling_images,
};
use enki_core::color::linear_luma;
use enki_core::preset::{Preset, builtin_presets, slugify_preset_name};
use enki_core::recipe::{CopyMask, EditRecipe, NamedVersion};
use enki_engine::{
    RegionView, RenderCache, RenderFlags, RenderedFrame, WorkingImage, auto_tone,
    auto_white_balance, geometry_output_dims, render_preview, render_region,
};
use enki_ui::library::{load_lut_for_recipe, working_from, write_export};
use serde_json::{Value, json};

use super::edits::{self, Frame};
use super::schema;
use crate::cli::same_file;

const PAGE: usize = 200;
const BEFORE: &str = "Before agent edit";
const AFTER: &str = "Agent edit";

pub struct Reply {
    pub data: Value,
    /// JPEG.
    pub image: Option<Vec<u8>>,
}

impl From<Value> for Reply {
    fn from(data: Value) -> Self {
        Self { data, image: None }
    }
}

struct Open {
    path: PathBuf,
    modified: Option<SystemTime>,
    image: WorkingImage,
    meta: ImageMetadata,
}

/// Keeps the last photo decoded between calls.
#[derive(Default)]
pub struct Session {
    open: Option<Open>,
}

struct Args<'a>(&'a Value);

impl<'a> Args<'a> {
    fn text(&self, key: &str) -> Option<&'a str> {
        self.0[key].as_str()
    }

    fn flag(&self, key: &str) -> Option<bool> {
        self.0[key].as_bool()
    }

    fn whole(&self, key: &str) -> Option<u32> {
        self.0[key].as_u64().map(|v| v as u32)
    }

    fn words(&self, key: &str) -> Option<Vec<&'a str>> {
        let list = self.0[key].as_array()?;
        Some(list.iter().filter_map(Value::as_str).collect())
    }

    fn path(&self, key: &str) -> Result<PathBuf, String> {
        let text = self.text(key).ok_or_else(|| format!("{key} is required"))?;
        std::path::absolute(text).map_err(|e| format!("{key}: {e}"))
    }
}

impl Session {
    pub fn call(&mut self, name: &str, args: &Value) -> Result<Reply, String> {
        let tools = schema::tools();
        let tool = tools.as_array().into_iter().flatten();
        let Some(tool) = tool.into_iter().find(|t| t["name"] == name) else {
            return Err(format!("unknown tool '{name}'"));
        };
        schema::check(&tool["inputSchema"], args, "")?;
        let a = Args(args);
        let run = AssertUnwindSafe(|| match name {
            "list_photos" => list_photos(&a),
            "view_photo" => self.view_photo(&a),
            "edit_photo" => self.edit_photo(&a),
            "list_presets" => list_presets(&a),
            "save_preset" => self.save_preset(&a),
            _ => self.export_photo(&a),
        });
        catch_unwind(run).unwrap_or_else(|_| {
            self.open = None;
            Err("Enki hit an internal error on this photo.".to_string())
        })
    }

    fn open(&mut self, path: &Path) -> Result<&mut Open, String> {
        let modified = std::fs::metadata(path)
            .and_then(|m| m.modified())
            .map_err(|e| format!("cannot open '{}': {e}", path.display()))
            .map(Some)?;
        let same = |o: &Open| o.path == path && o.modified == modified;
        if !self.open.as_ref().is_some_and(same) {
            self.open = None;
            let decoded = decode_image(path)?;
            let meta = decoded.metadata.clone();
            self.open = Some(Open {
                path: path.to_path_buf(),
                modified,
                image: working_from(decoded),
                meta,
            });
        }
        self.open.as_mut().ok_or_else(|| "no photo".to_string())
    }

    fn view_photo(&mut self, a: &Args) -> Result<Reply, String> {
        let path = a.path("path")?;
        let photo = self.open(&path)?;
        let record = load_photo_record(&path).unwrap_or_default();
        let flags = RenderFlags {
            bypass_edits: a.flag("original") == Some(true),
            ignore_crop: a.flag("uncropped") == Some(true),
            ..Default::default()
        };
        let region = a.0["region"].as_array().map(|r| {
            let at = |i: usize| r[i].as_f64().unwrap_or_default();
            [at(0), at(1), at(2), at(3)]
        });
        let size = a.whole("size").unwrap_or(1024);
        let (mut data, image) = photo.show(&record.recipe, flags, region, size)?;
        let m = &photo.meta;
        data["camera"] = json!({
            "model": m.camera_model, "lens": m.lens_model, "focal_length": m.focal_length,
            "aperture": m.aperture, "shutter_speed": m.shutter_speed, "iso": m.iso,
        });
        data["rating"] = record.rating.into();
        data["flag"] = flag_name(record.flag).into();
        data["versions"] = record.versions.iter().map(|v| v.name.as_str()).collect();
        Ok(Reply {
            data,
            image: Some(image),
        })
    }

    fn edit_photo(&mut self, a: &Args) -> Result<Reply, String> {
        let path = a.path("path")?;
        let photo = self.open(&path)?;
        let mut record = load_photo_record(&path).unwrap_or_default();
        let mut next = match a.text("start_from").unwrap_or("current") {
            "current" => record.recipe.clone(),
            "original" => EditRecipe::default(),
            name => {
                let found = record.versions.iter().find(|v| v.name == name);
                let missing = || {
                    let all: Vec<_> = record.versions.iter().map(|v| v.name.as_str()).collect();
                    format!("no version '{name}' (saved: {})", all.join(", "))
                };
                found.ok_or_else(missing)?.recipe.clone()
            }
        };
        if let Some(name) = a.text("preset") {
            let p = find_preset(name)?;
            next.apply_from(&p.recipe, p.mask);
        }
        for auto in a.words("auto").unwrap_or_default() {
            if auto == "tone" {
                next.light = auto_tone(&photo.image);
            } else {
                (next.color.temp, next.color.tint) = auto_white_balance(&photo.image);
            }
        }
        if let Some(changes) = a.0.get("changes") {
            next = edits::apply(&next, changes, Some(&photo.image))?;
        }
        load_lut_for_recipe(&next)?;

        let save = a.flag("save") != Some(false);
        if save && next != record.recipe {
            keep_versions(&mut record, &next);
            record.recipe = next.clone();
            save_photo_record(&path, &record, Config::load().storage)?;
        }
        let size = a.whole("size").unwrap_or(1024);
        let (mut data, image) = photo.show(&next, RenderFlags::default(), None, size)?;
        data["saved"] = save.into();
        data["versions"] = record.versions.iter().map(|v| v.name.as_str()).collect();
        Ok(Reply {
            data,
            image: Some(image),
        })
    }

    fn save_preset(&mut self, a: &Args) -> Result<Reply, String> {
        let name = a.text("name").unwrap_or_default().trim();
        let mut id = slugify_preset_name(name);
        if name.is_empty() || id.is_empty() {
            return Err("name: use at least one letter or digit".into());
        }
        let clashes = |p: &Preset| p.id == id || p.name.eq_ignore_ascii_case(name);
        if builtin_presets().iter().any(clashes) {
            return Err(format!("'{name}' is a built-in preset; pick another name"));
        }
        if let Some(old) = list_user_presets().into_iter().find(clashes) {
            if a.flag("overwrite") != Some(true) {
                return Err(format!(
                    "a preset named '{}' already exists; set overwrite to replace it",
                    old.name
                ));
            }
            id = old.id;
        }

        let changes = a.0.get("changes");
        let mut look = EditRecipe::default();
        let mut image = None;
        if a.text("path").is_some() {
            let path = a.path("path")?;
            image = Some(&self.open(&path)?.image);
            look = load_photo_record(&path).unwrap_or_default().recipe;
        } else if changes.is_none() {
            return Err("give a photo path, changes, or both".into());
        }
        if let Some(c) = changes {
            look = edits::apply(&look, c, image)?;
        }
        load_lut_for_recipe(&look)?;
        let mask = match a.words("include") {
            Some(groups) => copy_mask(&groups),
            None => CopyMask::default(),
        };
        let mut recipe = EditRecipe::default();
        recipe.apply_from(&look, mask);
        if recipe.is_identity() {
            return Err("this look has no edits in the included groups".into());
        }
        let preset = Preset {
            id,
            name: name.to_string(),
            category: "User".to_string(),
            recipe,
            mask,
            builtin: false,
            swatch_rgb: [0xE8, 0x26, 0x2D],
        };
        let file = save_user_preset(&preset)?;
        let mut data = preset_info(&preset, true)?;
        data["file"] = file.to_string_lossy().into();
        Ok(data.into())
    }

    fn export_photo(&mut self, a: &Args) -> Result<Reply, String> {
        let (path, output) = (a.path("path")?, a.path("output")?);
        let format = ExportFormat::from_path(&output)
            .ok_or("output: end the file name in .jpg, .png, .webp, or .tif")?;
        if same_file(&path, &output) {
            return Err("the output would overwrite the original photo".into());
        }
        if output.exists() && a.flag("overwrite") != Some(true) {
            return Err(format!(
                "'{}' already exists; set overwrite to replace it",
                output.display()
            ));
        }
        let options = ExportOptions {
            format,
            quality: a.whole("quality").unwrap_or(92) as u8,
            max_long_edge: a.whole("long_edge"),
            sixteen_bit: a.flag("sixteen_bit") == Some(true),
            display_p3: a.flag("display_p3") == Some(true),
            keep_exif: a.flag("keep_exif") != Some(false),
            ..Default::default()
        };
        let photo = self.open(&path)?;
        if photo.meta.incomplete {
            return Err(INCOMPLETE.into());
        }
        let recipe = load_photo_record(&path).unwrap_or_default().recipe;
        let lut = load_lut_for_recipe(&recipe)?;
        let to = |_| output.clone();
        let (image, exif) = (&mut photo.image, &photo.meta.exif);
        let (file, w, h) = write_export(image, exif, &recipe, lut.as_ref(), &options, to)?;
        Ok(json!({"file": file.to_string_lossy(), "width": w, "height": h}).into())
    }
}

impl Open {
    fn show(
        &mut self,
        recipe: &EditRecipe,
        flags: RenderFlags,
        region: Option<[f64; 4]>,
        size: u32,
    ) -> Result<(Value, Vec<u8>), String> {
        let image = &mut self.image;
        let lut = load_lut_for_recipe(recipe)?;
        let mut cache = RenderCache::default();
        let whole = render_preview(image, recipe, lut.as_ref(), flags, &mut cache);
        let mut geometry = recipe.geometry;
        if flags.ignore_crop {
            geometry.crop = Default::default();
        }
        let (w, h) = geometry_output_dims(image.width(), image.height(), &geometry);
        let tones = tones(&whole);
        let frame = match region {
            None => whole,
            Some([x, y, rw, rh]) => {
                let (fw, fh) = (w as f64, h as f64);
                let scale = (size as f64 / (rw * fw).max(rh * fh).max(1.0)).min(1.0);
                let px = |v: f64| (v * scale).round() as u32;
                let view = RegionView {
                    full: [px(fw).max(1), px(fh).max(1)],
                    rect: [
                        px(x * fw),
                        px(y * fh),
                        px(rw * fw).max(1),
                        px(rh * fh).max(1),
                    ],
                };
                render_region(image, recipe, lut.as_ref(), flags, view, &cache)
            }
        };
        let rgba = &frame.rgba;
        let at = |i: usize| rgba[i / 3 * 4 + i % 3];
        let (pw, ph, rgb) = downsample_rgb8(at, frame.width, frame.height, size, size);
        let shown = Frame::new(image, &recipe.geometry, &recipe.optics);
        let mut data = json!({
            "path": self.path.to_string_lossy(),
            "width": w,
            "height": h,
            "edits": edits::describe(recipe, Some(&shown))?,
            "tones": tones,
        });
        if self.meta.incomplete {
            data["warning"] = INCOMPLETE.into();
        }
        Ok((data, encode_jpeg(pw, ph, &rgb, 82)?))
    }
}

/// Brightness statistics of the rendered photo, `0..=255`.
fn tones(frame: &RenderedFrame) -> Value {
    let mut bins = [0u64; 256];
    let mut sum = [0u64; 3];
    for p in frame.rgba.as_chunks::<4>().0 {
        let y = linear_luma([p[0] as f32, p[1] as f32, p[2] as f32]);
        bins[(y.round() as usize).min(255)] += 1;
        (0..3).for_each(|c| sum[c] += p[c] as u64);
    }
    let n = (frame.width as u64 * frame.height as u64).max(1);
    let level = |share: f64| {
        let mut left = (n as f64 * share) as u64;
        let past = |b: &u64| {
            let hit = left < *b;
            left = left.saturating_sub(*b);
            hit
        };
        bins.iter().position(past).unwrap_or(255)
    };
    let percent = |v: u64| (v as f64 / n as f64 * 1e4).round() / 1e2;
    json!({
        "darkest_1pct": level(0.01),
        "shadows_10pct": level(0.10),
        "median": level(0.50),
        "highlights_90pct": level(0.90),
        "brightest_1pct": level(0.99),
        "average_rgb": sum.map(|s| s / n),
        "clipped_black_percent": percent(frame.histogram.shadow_clipped),
        "clipped_white_percent": percent(frame.histogram.highlight_clipped),
    })
}

/// Saves edits made by hand before they are replaced, and the agent's result next to them.
fn keep_versions(record: &mut PhotoEditRecord, next: &EditRecipe) {
    let created_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let version = |name: String, recipe: &EditRecipe| NamedVersion {
        name,
        created_unix,
        recipe: recipe.clone(),
    };
    let old = &record.recipe;
    let kept = old.is_identity() || record.versions.iter().any(|v| v.recipe == *old);
    if !kept {
        let taken = |name: &str| record.versions.iter().any(|v| v.name == name);
        let name = (1..)
            .map(|n| match n {
                1 => BEFORE.to_string(),
                n => format!("{BEFORE} {n}"),
            })
            .find(|n| !taken(n))
            .unwrap_or_default();
        let saved = version(name, old);
        record.versions.push(saved);
    }
    record.versions.retain(|v| v.name != AFTER);
    if !next.is_identity() {
        record.versions.push(version(AFTER.to_string(), next));
    }
}

fn flag_name(flag: i8) -> Option<&'static str> {
    match flag {
        1 => Some("pick"),
        -1 => Some("reject"),
        _ => None,
    }
}

fn list_photos(a: &Args) -> Result<Reply, String> {
    let folder = a.path("folder")?;
    if !folder.is_dir() {
        return Err(format!("'{}' is not a folder", folder.display()));
    }
    let all = list_sibling_images(&folder);
    let offset = a.whole("offset").unwrap_or(0) as usize;
    let photos: Vec<_> = all
        .iter()
        .skip(offset)
        .take(PAGE)
        .map(|p| {
            let r = load_photo_record(p).unwrap_or_default();
            let edits = (!r.recipe.is_identity()).then(|| r.recipe.modified_summary());
            json!({
                "path": p.to_string_lossy(), "rating": r.rating,
                "flag": flag_name(r.flag), "edits": edits,
            })
        })
        .collect();
    let next = offset + photos.len();
    Ok(json!({
        "total": all.len(),
        "photos": photos,
        "next_offset": (next < all.len()).then_some(next),
    })
    .into())
}

fn presets() -> impl Iterator<Item = Preset> {
    builtin_presets().into_iter().chain(list_user_presets())
}

fn find_preset(name: &str) -> Result<Preset, String> {
    let hit = |p: &Preset| p.id == name || p.name.eq_ignore_ascii_case(name);
    presets().find(hit).ok_or_else(|| {
        let names: Vec<_> = presets().map(|p| p.name).collect();
        format!("no preset '{name}' (saved: {})", names.join(", "))
    })
}

fn list_presets(a: &Args) -> Result<Reply, String> {
    if let Some(name) = a.text("name") {
        return Ok(preset_info(&find_preset(name)?, true)?.into());
    }
    let all: Result<Vec<_>, _> = presets().map(|p| preset_info(&p, false)).collect();
    Ok(json!({"presets": all?}).into())
}

fn preset_info(p: &Preset, settings: bool) -> Result<Value, String> {
    let mut info = json!({
        "name": p.name, "built_in": p.builtin, "edits": p.recipe.modified_summary(),
    });
    if settings {
        info["changes"] = edits::describe(&p.recipe, None)?;
        let mut mask = p.mask;
        let on = |g: &&&str| *slot(&mut mask, g);
        info["include"] = schema::CATEGORIES.iter().filter(on).copied().collect();
    }
    Ok(info)
}

fn slot<'a>(m: &'a mut CopyMask, group: &str) -> &'a mut bool {
    match group {
        "light" => &mut m.light,
        "curves" => &mut m.curves,
        "color" => &mut m.color,
        "hsl" => &mut m.hsl,
        "grading" => &mut m.grading,
        "lut" => &mut m.lut,
        "effects" => &mut m.effects,
        "detail" => &mut m.detail,
        "optics" => &mut m.optics,
        "masks" => &mut m.masks,
        "heals" => &mut m.heals,
        _ => &mut m.geometry,
    }
}

fn copy_mask(groups: &[&str]) -> CopyMask {
    let mut m = CopyMask::default();
    for g in schema::CATEGORIES {
        *slot(&mut m, g) = groups.contains(&g);
    }
    m
}
