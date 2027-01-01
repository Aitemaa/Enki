//! Edits as agents read and write them: named color bands, only changed settings, and positions
//! given in the photo as shown instead of source space.

use std::path::Path;

use enki_codec::recipe_io::{load_cube_lut, recipe_from_json_unclamped, recipe_to_json};
use enki_core::color::linear_srgb_to_oklab;
use enki_core::local::{MaskShape, OpticsParams};
use enki_core::recipe::{AspectPreset, CropRect, EditRecipe, GeometryParams, geometry_frame};
use enki_engine::{
    ViewMap, WorkingImage, eval_global_tone_color_linear, geometry_output_dims, sample_linear,
    suggest_offset,
};
use enki_ui::tools::aspect_crop;
use serde_json::{Map, Value, json};

use super::schema::{self, BANDS};

const LISTS: [&str; 3] = ["point_colors", "masks", "heals"];
const NEEDS_PHOTO: &str = "points on the photo only work together with a photo path";

type Point = [f32; 2];

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn mul(a: Point, b: Point) -> Point {
    [a[0] * b[0], a[1] * b[1]]
}

fn div(a: Point, b: Point) -> Point {
    [a[0] / b[0], a[1] / b[1]]
}

/// Converts between the photo as shown and source space for one crop, rotation, and lens setup.
pub struct Frame {
    map: ViewMap,
    /// Shown size divided by its long edge.
    size: Point,
}

impl Frame {
    pub fn new(image: &WorkingImage, geometry: &GeometryParams, optics: &OpticsParams) -> Self {
        let (sw, sh) = (image.width(), image.height());
        let (w, h) = geometry_output_dims(sw, sh, geometry);
        let long = w.max(h) as f32;
        Self {
            map: ViewMap::new(sw, sh, geometry, optics),
            size: [w as f32 / long, h as f32 / long],
        }
    }

    fn to_source(&self, recipe: &mut EditRecipe) {
        remap(recipe, &|p| self.map.to_source(p), self.size, [1.0; 2]);
    }

    fn to_shown(&self, recipe: &mut EditRecipe) {
        remap(recipe, &|p| self.map.from_source(p), [1.0; 2], self.size);
    }
}

/// Moves mask and heal positions through `point`; `from` and `to` scale each side to square units.
fn remap(recipe: &mut EditRecipe, point: &dyn Fn(Point) -> Point, from: Point, to: Point) {
    let vector = |p: Point, v: Point| {
        let d = div(v, from);
        mul(sub(point([p[0] + d[0], p[1] + d[1]]), point(p)), to)
    };
    let length = |v: Point| v[0].hypot(v[1]);
    let radius =
        |p: Point, r: f32| 0.5 * (length(vector(p, [r, 0.0])) + length(vector(p, [0.0, r])));

    let components = recipe.masks.iter_mut().flat_map(|m| &mut m.components);
    for c in components {
        match &mut c.shape {
            MaskShape::Linear { from, to } => {
                *from = point(*from);
                *to = point(*to);
            }
            MaskShape::Radial {
                center,
                radius: [rx, ry],
                angle_deg,
                ..
            } => {
                let (s, c) = angle_deg.to_radians().sin_cos();
                let a = vector(*center, [*rx * c, *rx * s]);
                let b = vector(*center, [-*ry * s, *ry * c]);
                (*rx, *ry) = (length(a), length(b));
                *angle_deg = a[1].atan2(a[0]).to_degrees().rem_euclid(360.0);
                *center = point(*center);
            }
            MaskShape::Brush { strokes } => {
                for s in strokes.iter_mut().filter(|s| !s.points.is_empty()) {
                    s.radius = radius(s.points[0], s.radius);
                    s.points.iter_mut().for_each(|p| *p = point(*p));
                }
            }
            MaskShape::LumaRange { .. } | MaskShape::ColorRange { .. } => {}
        }
    }
    for h in recipe.heals.iter_mut().filter(|h| !h.points.is_empty()) {
        let p = h.points[0];
        let source = [p[0] + h.offset[0], p[1] + h.offset[1]];
        h.offset = sub(point(source), point(p));
        h.radius = radius(p, h.radius);
        h.points.iter_mut().for_each(|p| *p = point(*p));
    }
}

/// Every setting, in the format of `changes`.
fn full(recipe: &EditRecipe) -> Result<Map<String, Value>, String> {
    let text = recipe_to_json(recipe)?;
    let parsed = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let Value::Object(mut all) = parsed else {
        return Err("the edits could not be read".into());
    };
    for key in ["version", "rating", "flag", "versions"] {
        all.remove(key);
    }
    for key in LISTS {
        all.entry(key).or_insert_with(|| json!([]));
    }
    if let Some(hsl) = all.get_mut("hsl").and_then(Value::as_object_mut)
        && let Some(Value::Array(bands)) = hsl.remove("bands")
    {
        hsl.extend(BANDS.iter().map(|b| b.to_string()).zip(bands));
    }
    if let Some(lut) = all.get_mut("lut").and_then(Value::as_object_mut) {
        lut.remove("name");
    }
    Ok(all)
}

fn to_recipe(mut all: Map<String, Value>) -> Result<EditRecipe, String> {
    if let Some(hsl) = all.get_mut("hsl").and_then(Value::as_object_mut) {
        let bands: Vec<_> = BANDS.iter().filter_map(|b| hsl.remove(*b)).collect();
        if !bands.is_empty() {
            hsl.insert("bands".into(), bands.into());
        }
    }
    recipe_from_json_unclamped(&Value::Object(all).to_string())
}

/// Drops everything that equals its default.
fn prune(value: &mut Value, default: &Value) {
    if let (Some(map), Some(default)) = (value.as_object_mut(), default.as_object()) {
        for (key, d) in default {
            if let Some(v) = map.get_mut(key) {
                prune(v, d);
                if v == d || v.as_object().is_some_and(Map::is_empty) {
                    map.remove(key);
                }
            }
        }
    }
}

fn round(value: &mut Value) {
    match value {
        Value::Number(n) if n.is_f64() => {
            let v = n.as_f64().unwrap_or_default();
            *value = json!((v * 1e4).round() / 1e4);
        }
        Value::Array(a) => a.iter_mut().for_each(round),
        Value::Object(o) => o.values_mut().for_each(round),
        _ => {}
    }
}

/// The settings that differ from an unedited photo.
pub fn describe(recipe: &EditRecipe, frame: Option<&Frame>) -> Result<Value, String> {
    let mut shown = recipe.clone();
    if let Some(f) = frame {
        f.to_shown(&mut shown);
    }
    let mut out = Value::Object(full(&shown)?);
    prune(&mut out, &Value::Object(full(&EditRecipe::default())?));
    for mask in out["masks"].as_array_mut().into_iter().flatten() {
        if let Some(s) = mask["sliders"].as_object_mut() {
            s.retain(|_, v| v.as_f64() != Some(0.0));
        }
    }
    if out["masks"].is_null() {
        out.as_object_mut().map(|o| o.remove("masks"));
    }
    round(&mut out);
    Ok(out)
}

fn merge(base: &mut Value, patch: &Value, default: &Value) {
    match (base.as_object_mut(), patch.as_object()) {
        (Some(base), Some(patch)) => {
            for (key, p) in patch {
                merge(&mut base[key.as_str()], p, &default[key.as_str()]);
            }
        }
        _ if patch.is_null() => *base = default.clone(),
        _ => *base = patch.clone(),
    }
}

fn as_point(v: &Value) -> Option<Point> {
    let at = |i: usize| Some(v.get(i)?.as_f64()? as f32);
    Some([at(0)?, at(1)?])
}

/// Applies `changes` on top of `recipe`. Points refer to the photo as `recipe` shows it.
pub fn apply(
    recipe: &EditRecipe,
    changes: &Value,
    image: Option<&WorkingImage>,
) -> Result<EditRecipe, String> {
    schema::check(&schema::changes(), changes, "changes")?;
    let patch = changes.as_object().ok_or("changes: expected an object")?;

    let mut base = Value::Object(full(recipe)?);
    let sliders: Map<_, _> = patch
        .iter()
        .filter(|(k, _)| !LISTS.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let default = Value::Object(full(&EditRecipe::default())?);
    merge(&mut base, &Value::Object(sliders), &default);
    let Value::Object(mut base) = base else {
        return Err("changes: expected an object".into());
    };
    LISTS.iter().for_each(|k| drop(base.remove(*k)));
    let mut next = to_recipe(base)?;
    next.point_colors.clone_from(&recipe.point_colors);
    next.masks.clone_from(&recipe.masks);
    next.heals.clone_from(&recipe.heals);
    next.lut.name = match &next.lut.path {
        Some(p) if *p == recipe.lut.path.clone().unwrap_or_default() => recipe.lut.name.clone(),
        Some(p) => Some(lut_name(p)?),
        None => None,
    };
    let geometry = &changes["geometry"];
    if geometry["aspect"].is_string() && geometry["crop"].is_null() {
        next.geometry.crop = shaped_crop(&next.geometry, image)?;
    }

    let mut lists = Map::new();
    for key in LISTS {
        if let Some(v) = patch.get(key) {
            let list = if v.is_null() { json!([]) } else { v.clone() };
            lists.insert(key.into(), list);
        }
    }
    if !lists.is_empty() {
        let frame = image.map(|i| Frame::new(i, &recipe.geometry, &recipe.optics));
        fill_in(&mut lists, &next, image.zip(frame.as_ref()))?;
        let mut added = to_recipe(lists.clone())?;
        match &frame {
            Some(f) => f.to_source(&mut added),
            None if added.masks.is_empty() && added.heals.is_empty() => {}
            None => return Err(NEEDS_PHOTO.into()),
        }
        if lists.contains_key("point_colors") {
            next.point_colors = added.point_colors;
        }
        if lists.contains_key("masks") {
            next.masks = added.masks;
        }
        if lists.contains_key("heals") {
            next.heals = added.heals;
        }
    }
    next.clamp_in_place();
    Ok(next)
}

fn entries(list: Option<&mut Value>) -> impl Iterator<Item = &mut Map<String, Value>> {
    let items = list.and_then(Value::as_array_mut).into_iter().flatten();
    items.filter_map(Value::as_object_mut)
}

/// Replaces picked points with their color and chooses missing heal sources.
fn fill_in(
    lists: &mut Map<String, Value>,
    look: &EditRecipe,
    photo: Option<(&WorkingImage, &Frame)>,
) -> Result<(), String> {
    let pick = |entry: &mut Map<String, Value>, mixer: bool| -> Result<(), String> {
        let Some(at) = entry.remove("at") else {
            return Ok(());
        };
        let (image, frame) = photo.ok_or(NEEDS_PHOTO)?;
        let p = as_point(&at).ok_or("at: expected [x, y]")?;
        let mut rgb = sample_linear(image, frame.map.to_source(p));
        if mixer {
            let before_mixer = EditRecipe {
                light: look.light,
                curves: look.curves.clone(),
                color: look.color,
                ..Default::default()
            };
            rgb = eval_global_tone_color_linear(rgb, &before_mixer);
        }
        entry.insert("lab".into(), json!(linear_srgb_to_oklab(rgb)));
        Ok(())
    };
    for entry in entries(lists.get_mut("point_colors")) {
        pick(entry, true)?;
        if !entry.contains_key("lab") {
            return Err("point_colors: each entry needs at or lab".into());
        }
    }
    for mask in entries(lists.get_mut("masks")) {
        for component in entries(mask.get_mut("components")) {
            if let Some(shape) = component.get_mut("shape").and_then(Value::as_object_mut) {
                pick(shape, false)?;
            }
        }
    }
    for heal in entries(lists.get_mut("heals")) {
        if heal.contains_key("offset") {
            continue;
        }
        let (image, frame) = photo.ok_or(NEEDS_PHOTO)?;
        heal.insert("offset".into(), json!([0.0, 0.0]));
        let one = Map::from_iter([("heals".to_string(), json!([heal]))]);
        let mut placed = to_recipe(one)?;
        frame.to_source(&mut placed);
        let Some(spot) = placed.heals.first() else {
            continue;
        };
        let n = spot.points.len() as f32;
        let sum = |axis: usize| spot.points.iter().map(|p| p[axis]).sum::<f32>();
        let center = [sum(0) / n, sum(1) / n];
        let far = |p: &Point| (p[0] - center[0]).hypot(p[1] - center[1]);
        let reach = spot.points.iter().map(far).fold(0.0, f32::max);
        let offset = suggest_offset(&image.proxy, center, reach + spot.radius);
        let first = spot.points[0];
        let from = [first[0] + offset[0], first[1] + offset[1]];
        let shown = sub(frame.map.from_source(from), frame.map.from_source(first));
        heal.insert("offset".into(), json!(shown));
    }
    Ok(())
}

fn lut_name(path: &str) -> Result<String, String> {
    if let Some(name) = path.strip_prefix("builtin:") {
        return Ok(name.to_string());
    }
    let path = Path::new(path);
    if !path.is_absolute() {
        return Err("lut.path: use the full path of the .cube file".into());
    }
    let lut = load_cube_lut(path)?;
    let stem = || path.file_stem().unwrap_or_default().to_string_lossy();
    Ok(if lut.title.is_empty() {
        stem().into_owned()
    } else {
        lut.title
    })
}

fn shaped_crop(g: &GeometryParams, image: Option<&WorkingImage>) -> Result<CropRect, String> {
    let image = image.ok_or("geometry.aspect needs a photo path or an explicit crop")?;
    let (w, h) = geometry_frame(image.width(), image.height(), g);
    let shape = w as f32 / h as f32;
    Ok(match g.aspect_preset.ratio(shape) {
        Some(ratio) => aspect_crop(ratio, shape),
        None if g.aspect_preset == AspectPreset::Original => CropRect::default(),
        None => g.crop,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use enki_core::local::{HealSpot, Mask, MaskKind};

    fn photo() -> WorkingImage {
        let rgb = (0..300 * 200).flat_map(|i| [(i % 251) as u8, 120, 60]);
        WorkingImage::from_rgb8(300, 200, rgb.collect())
    }

    fn bounds(schema: &Value, value: &Value, path: &str) {
        let props = schema["properties"].as_object().unwrap();
        for (key, v) in value.as_object().unwrap() {
            let at = format!("{path}.{key}");
            let sub = props.get(key).unwrap_or_else(|| panic!("{at} is missing"));
            if v.is_object() {
                bounds(sub, v, &at);
            }
        }
    }

    #[test]
    fn the_schema_covers_every_setting() {
        let all = Value::Object(full(&EditRecipe::default()).unwrap());
        bounds(&schema::changes(), &all, "changes");
        assert_eq!(all.as_object().unwrap().len(), schema::CATEGORIES.len() + 1);
    }

    fn extremes(schema: &Value, end: &str) -> Option<Value> {
        match schema["type"].as_str()? {
            "object" => Some(
                schema["properties"]
                    .as_object()?
                    .iter()
                    .filter_map(|(k, s)| Some((k.clone(), extremes(s, end)?)))
                    .collect(),
            ),
            "number" | "integer" => Some(schema[end].clone()),
            _ => None,
        }
    }

    #[test]
    fn allowed_values_are_never_clamped() {
        for end in ["minimum", "maximum"] {
            let mut want = extremes(&schema::changes(), end).unwrap();
            for wheel in ["shadows", "midtones", "highlights", "global"] {
                want["grading"][wheel]["hue"] = json!(180.0);
            }
            let next = apply(&EditRecipe::default(), &want, None).unwrap();
            let mut got = Value::Object(full(&next).unwrap());
            for (group, values) in want.as_object().unwrap() {
                for (key, v) in values.as_object().unwrap() {
                    let found = got[group][key].take();
                    if v.is_number() {
                        assert_eq!(found.as_f64(), v.as_f64(), "{group}.{key}");
                    }
                }
            }
        }
    }

    #[test]
    fn mistakes_name_the_setting() {
        let try_it = |changes: Value| apply(&EditRecipe::default(), &changes, None).unwrap_err();
        assert!(try_it(json!({"light": {"brightness": 5}})).contains("'brightness'"));
        assert!(try_it(json!({"light": {"exposure": 9}})).contains("changes.light.exposure"));
        assert!(try_it(json!({"sky": null})).contains("'sky'"));
        assert!(try_it(json!({"light": {"brightness": null}})).contains("'brightness'"));
        assert!(
            try_it(json!({"heals": [{"points": [[0.5, 0.5]], "radius": 0.1}]})).contains("photo")
        );
    }

    #[test]
    fn changes_leave_other_settings_alone_and_null_resets() {
        let mut r = EditRecipe::default();
        r.light.exposure = 1.0;
        r.light.contrast = 20.0;
        r.color.temp = 12.0;
        let next = apply(
            &r,
            &json!({"light": {"exposure": 0.5}, "color": null}),
            None,
        )
        .unwrap();
        assert_eq!((next.light.exposure, next.light.contrast), (0.5, 20.0));
        assert_eq!(next.color.temp, 0.0);
        let next = apply(&r, &json!({"light": {"contrast": null}}), None).unwrap();
        assert_eq!((next.light.exposure, next.light.contrast), (1.0, 0.0));
        let next = apply(&r, &json!({"hsl": {"aqua": {"hue": -20}}}), None).unwrap();
        assert_eq!(next.hsl.bands[4].hue, -20.0);
    }

    fn turned() -> EditRecipe {
        let mut r = EditRecipe::default();
        r.geometry.rotate_90 = 1;
        r.geometry.flip_h = true;
        r.geometry.straighten_deg = 5.0;
        r.geometry.crop = CropRect {
            x: 0.55,
            y: 0.1,
            w: 0.3,
            h: 0.4,
        };
        r
    }

    #[test]
    fn positions_survive_the_trip_through_a_cropped_and_turned_view() {
        let image = photo();
        let mut r = turned();
        r.masks = vec![
            Mask::new("a".into(), MaskKind::Linear.default_shape([1.0, 0.66])),
            Mask::new("b".into(), MaskKind::Radial.default_shape([1.0, 0.66])),
        ];
        r.heals.push(HealSpot {
            clone_mode: false,
            points: vec![[0.05, 0.6]],
            offset: [0.1, -0.05],
            radius: 0.02,
            feather: 50.0,
            opacity: 100.0,
        });
        let frame = Frame::new(&image, &r.geometry, &r.optics);
        let shown = describe(&r, Some(&frame)).unwrap();
        let lists = json!({"masks": shown["masks"], "heals": shown["heals"]});
        let back = apply(&r, &lists, Some(&image)).unwrap();
        let near =
            |a: Point, b: Point| assert!(sub(a, b).iter().all(|d| d.abs() < 2e-3), "{a:?} {b:?}");
        near(back.heals[0].points[0], [0.05, 0.6]);
        near(back.heals[0].offset, [0.1, -0.05]);
        assert!((back.heals[0].radius - 0.02).abs() < 1e-3);
        let MaskShape::Linear { from, to } = back.masks[0].components[0].shape else {
            panic!("expected a linear mask");
        };
        near(from, [0.5, 0.66 * 0.15]);
        near(to, [0.5, 0.66 * 0.55]);
        let MaskShape::Radial { center, radius, .. } = back.masks[1].components[0].shape else {
            panic!("expected a radial mask");
        };
        near(center, [0.5, 0.33]);
        near(radius, [0.25, 0.165]);
    }

    #[test]
    fn a_heal_without_a_source_gets_one() {
        let image = photo();
        let spot = json!({"heals": [{"points": [[0.5, 0.5]], "radius": 0.03}]});
        let next = apply(&turned(), &spot, Some(&image)).unwrap();
        assert!(next.heals[0].offset[0].hypot(next.heals[0].offset[1]) > 0.01);
    }

    #[test]
    fn untouched_masks_keep_their_exact_values() {
        let mut r = turned();
        let shape = MaskKind::Radial.default_shape([1.0, 0.66]);
        r.masks.push(Mask::new("a".into(), shape));
        let next = apply(&r, &json!({"light": {"exposure": 1}}), Some(&photo())).unwrap();
        assert_eq!(next.masks, r.masks);
    }

    #[test]
    fn an_aspect_crops_to_that_shape() {
        let square = json!({"geometry": {"aspect": "1:1"}});
        let next = apply(&EditRecipe::default(), &square, Some(&photo())).unwrap();
        assert!((next.geometry.crop.w - 2.0 / 3.0).abs() < 1e-4);
        assert_eq!(next.geometry.crop.h, 1.0);
    }
}
