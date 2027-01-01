//! JSON Schemas for the agent tools, and the check that rejects input outside them.

use serde_json::{Value, json};

pub const BANDS: [&str; 8] = [
    "red", "orange", "yellow", "green", "aqua", "blue", "purple", "magenta",
];
pub const CATEGORIES: [&str; 12] = [
    "light", "curves", "color", "hsl", "grading", "lut", "effects", "detail", "optics", "masks",
    "heals", "geometry",
];
pub const MAX_PREVIEW: u32 = 2048;

fn num(lo: f64, hi: f64) -> Value {
    json!({"type": "number", "minimum": lo, "maximum": hi})
}

fn about(mut schema: Value, text: &str) -> Value {
    schema["description"] = text.into();
    schema
}

fn object(props: Value) -> Value {
    json!({"type": "object", "properties": props, "additionalProperties": false})
}

fn list(item: Value, min: usize, max: usize) -> Value {
    json!({"type": "array", "items": item, "minItems": min, "maxItems": max})
}

fn sliders(names: &[&str]) -> serde_json::Map<String, Value> {
    let both = |n: &&str| (n.to_string(), num(-100.0, 100.0));
    names.iter().map(both).collect()
}

fn choice(options: &[&str]) -> Value {
    json!({"type": "string", "enum": options})
}

fn point(text: &str) -> Value {
    about(list(num(-20.0, 21.0), 2, 2), text)
}

fn curve(text: &str) -> Value {
    about(list(list(num(0.0, 1.0), 2, 2), 2, 16), text)
}

fn lab() -> Value {
    about(
        list(num(-1.5, 1.5), 3, 3),
        "Oklab color, when already known. Use `at` otherwise.",
    )
}

/// The `changes` object: everything Enki can adjust.
pub fn changes() -> Value {
    let mut light = sliders(&["contrast", "highlights", "shadows", "whites", "blacks"]);
    light.insert("exposure".into(), about(num(-5.0, 5.0), "In stops"));

    let mut parametric = sliders(&["highlights", "lights", "darks", "shadows"]);
    parametric.insert("splits".into(), list(num(0.1, 0.9), 3, 3));

    let band = object(sliders(&["hue", "saturation", "luminance"]).into());
    let mut hsl: serde_json::Map<_, _> = BANDS
        .iter()
        .map(|b| (b.to_string(), band.clone()))
        .collect();
    hsl.insert(
        "bw_mix".into(),
        json!({"type": "boolean", "description": "Black and white; band luminance sets each color's gray"}),
    );

    let wheel = object(json!({
        "hue": num(0.0, 360.0), "sat": num(0.0, 100.0), "lum": num(-100.0, 100.0),
    }));

    let mut effects = sliders(&["texture", "clarity", "dehaze", "vignette_roundness"]);
    effects.insert(
        "vignette_amount".into(),
        about(num(-100.0, 100.0), "Negative darkens the corners"),
    );
    for n in [
        "vignette_midpoint",
        "vignette_feather",
        "vignette_highlights",
        "grain_amount",
        "grain_size",
        "grain_roughness",
    ] {
        effects.insert(n.into(), num(0.0, 100.0));
    }

    let mut local = sliders(&[
        "contrast",
        "highlights",
        "shadows",
        "whites",
        "blacks",
        "temp",
        "tint",
        "saturation",
        "hue",
        "texture",
        "clarity",
        "dehaze",
        "sharpness",
    ]);
    local.insert("exposure".into(), num(-5.0, 5.0));
    local.insert("noise".into(), num(0.0, 100.0));

    let mut optics = sliders(&["ca_red", "ca_blue", "distortion", "vignette"]);
    for n in ["defringe_purple", "defringe_green", "vignette_midpoint"] {
        optics.insert(n.into(), num(0.0, 100.0));
    }

    let mut perspective = sliders(&["vertical", "horizontal", "aspect", "offset_x", "offset_y"]);
    perspective.insert("scale".into(), num(50.0, 150.0));

    let stroke = json!({
        "type": "object",
        "properties": {
            "points": list(point("[x, y]"), 1, 2000),
            "radius": num(0.001, 1.0),
            "feather": num(0.0, 100.0),
            "flow": num(1.0, 100.0),
            "erase": {"type": "boolean"},
        },
        "required": ["points", "radius"],
        "additionalProperties": false,
    });
    let shape = json!({
        "type": "object",
        "description": "linear needs from (full effect) and to (no effect). radial needs center and radius. brush needs strokes. luma_range needs lo, hi, falloff. color_range needs at (or lab) and range.",
        "properties": {
            "type": choice(&["linear", "radial", "brush", "luma_range", "color_range"]),
            "from": point("[x, y]"),
            "to": point("[x, y]"),
            "center": point("[x, y]"),
            "radius": about(list(num(0.001, 20.0), 2, 2), "Half width and half height, as fractions of the shown photo's long edge"),
            "angle_deg": num(-360.0, 360.0),
            "feather": num(0.0, 100.0),
            "strokes": list(stroke, 1, 200),
            "lo": num(0.0, 100.0),
            "hi": num(0.0, 100.0),
            "falloff": num(0.0, 100.0),
            "at": point("Pick the color at [x, y]"),
            "lab": lab(),
            "range": num(1.0, 100.0),
        },
        "required": ["type"],
        "additionalProperties": false,
    });
    let mask = json!({
        "type": "object",
        "properties": {
            "name": {"type": "string"},
            "enabled": {"type": "boolean"},
            "invert": {"type": "boolean"},
            "components": list(json!({
                "type": "object",
                "properties": {
                    "op": choice(&["add", "subtract", "intersect"]),
                    "invert": {"type": "boolean"},
                    "shape": shape,
                },
                "required": ["shape"],
                "additionalProperties": false,
            }), 1, 32),
            "sliders": object(local.into()),
            "curve": curve("Tone curve inside the mask"),
        },
        "required": ["name", "components"],
        "additionalProperties": false,
    });
    let heal = json!({
        "type": "object",
        "properties": {
            "points": list(point("[x, y]"), 1, 2000),
            "radius": about(num(0.001, 0.5), "As a fraction of the shown photo's long edge"),
            "offset": point("Where to copy from, relative to the points. Leave out to let Enki choose."),
            "clone": {"type": "boolean", "description": "Copy exactly instead of blending"},
            "feather": num(0.0, 100.0),
            "opacity": num(0.0, 100.0),
        },
        "required": ["points", "radius"],
        "additionalProperties": false,
    });

    let mut all = object(json!({
        "light": object(light.into()),
        "curves": object(json!({
            "parametric": object(parametric.into()),
            "master": curve("Points [input, output] from 0 to 1, in input order. [[0,0],[1,1]] is neutral."),
            "red": curve("Red channel"),
            "green": curve("Green channel"),
            "blue": curve("Blue channel"),
        })),
        "color": about(
            object(sliders(&["temp", "tint", "vibrance", "saturation"]).into()),
            "temp: positive is warmer. tint: positive is more magenta.",
        ),
        "hsl": about(object(hsl.into()), "Adjusts one color family at a time"),
        "point_colors": about(list(json!({
            "type": "object",
            "properties": {
                "at": point("Pick the color at [x, y]"),
                "lab": lab(),
                "hue": num(-100.0, 100.0),
                "sat": num(-100.0, 100.0),
                "lum": num(-100.0, 100.0),
                "range": num(0.0, 100.0),
                "falloff": num(0.0, 100.0),
            },
            "additionalProperties": false,
        }), 0, 8), "Shifts one exact color. Replaces the whole list."),
        "grading": about(object(json!({
            "shadows": wheel, "midtones": wheel, "highlights": wheel, "global": wheel,
            "blending": num(0.0, 100.0), "balance": num(-100.0, 100.0),
        })), "Color grading wheels. hue 0 red, 60 yellow, 120 green, 180 cyan, 240 blue, 300 magenta."),
        "lut": object(json!({
            "path": {
                "type": "string",
                "description": "Full path of a .cube file, or builtin:Kodak Warm, builtin:Fuji Cool, builtin:Matte Cinema, builtin:Noir Mono",
            },
            "intensity": num(0.0, 200.0),
            "placement": about(choice(&["look", "profile"]), "look: after the other edits. profile: before them."),
        })),
        "effects": object(effects.into()),
        "detail": object(json!({
            "sharpen_amount": num(0.0, 150.0),
            "sharpen_radius": num(0.5, 3.0),
            "sharpen_detail": num(0.0, 100.0),
            "sharpen_masking": num(0.0, 100.0),
            "nr_luma": num(0.0, 100.0),
            "nr_luma_detail": num(0.0, 100.0),
            "nr_luma_contrast": num(0.0, 100.0),
            "nr_color": num(0.0, 100.0),
            "nr_color_detail": num(0.0, 100.0),
            "nr_color_smooth": num(0.0, 100.0),
        })),
        "optics": object(optics.into()),
        "geometry": object(json!({
            "crop": about(list(num(0.0, 1.0), 4, 4), "[x, y, width, height] as fractions of the uncropped photo"),
            "aspect": about(
                choice(&["original", "free", "1:1", "4:5", "3:2", "16:9", "2:3", "4:3", "9:16"]),
                "Without crop, applies the largest centered crop of this shape",
            ),
            "straighten_deg": num(-45.0, 45.0),
            "rotate_90": {"type": "integer", "minimum": 0, "maximum": 3, "description": "Quarter turns clockwise"},
            "flip_h": {"type": "boolean"},
            "flip_v": {"type": "boolean"},
            "perspective": object(perspective.into()),
        })),
        "masks": about(list(mask, 0, 64), "Local adjustments. Replaces the whole list, so include the masks to keep."),
        "heals": about(list(heal, 0, 500), "Removes spots and small objects. Replaces the whole list, so include the ones to keep."),
    }));
    all["description"] = "Only the settings to change; the rest stay as they are. Values are absolute, not relative to the current ones. null resets a setting or a whole group. Points are [x, y] from 0 to 1, left to right and top to bottom, in the photo as shown before this change.".into();
    all
}

fn photo() -> Value {
    json!({"type": "string", "description": "Full path of the photo"})
}

fn preview_size() -> Value {
    json!({"type": "integer", "minimum": 256, "maximum": MAX_PREVIEW, "description": "Long edge of the returned picture in pixels (default 1024)"})
}

/// Tool definitions in the shape `tools/list` returns.
pub fn tools() -> Value {
    let tool = |name: &str, title: &str, hints: Value, text: &str, required: &[&str], props| {
        let mut input = object(props);
        input["required"] = json!(required);
        let mut annotations = hints;
        annotations["openWorldHint"] = false.into();
        json!({
            "name": name, "title": title, "description": text,
            "inputSchema": input, "annotations": annotations,
        })
    };
    let reads = json!({"readOnlyHint": true});
    json!([
        tool(
            "list_photos",
            "List photos",
            reads.clone(),
            "Lists the photos in a folder with their star rating, pick/reject flag, and which kinds of edits they have.",
            &["folder"],
            json!({
                "folder": {"type": "string", "description": "Full path of the folder"},
                "offset": {"type": "integer", "minimum": 0, "maximum": 1_000_000, "description": "Photos to skip, for folders longer than one page"},
            }),
        ),
        tool(
            "view_photo",
            "View photo",
            reads.clone(),
            "Shows a photo with its current edits, plus its settings, versions, camera data, and tone statistics. Call this before editing.",
            &["path"],
            json!({
                "path": photo(),
                "original": {"type": "boolean", "description": "Show it without edits, except crop and rotation"},
                "uncropped": {"type": "boolean", "description": "Show the whole frame, to plan a crop. Do not take mask or heal points from this view."},
                "region": about(list(num(0.0, 1.0), 4, 4), "Zoom into [x, y, width, height] of the shown photo, to judge sharpness, noise, or spots"),
                "size": preview_size(),
            }),
        ),
        tool(
            "edit_photo",
            "Edit photo",
            json!({"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true}),
            "Edits a photo and shows the result. The original file is never changed: edits are saved the way the Enki app saves them, and an open Enki window updates by itself. Steps run in this order: start_from, preset, auto, changes. Earlier edits made by hand are kept as a version named \"Before agent edit\".",
            &["path"],
            json!({
                "path": photo(),
                "changes": changes(),
                "preset": {"type": "string", "description": "Name of a preset to apply"},
                "auto": about(list(choice(&["tone", "white_balance"]), 1, 2), "Let Enki solve these from the photo"),
                "start_from": {"type": "string", "description": "current (default), original, or the name of a saved version"},
                "save": {"type": "boolean", "description": "false only previews the result (default true)"},
                "size": preview_size(),
            }),
        ),
        tool(
            "list_presets",
            "List presets",
            reads,
            "Lists built-in and saved presets. With a name, returns that preset's settings.",
            &[],
            json!({"name": {"type": "string"}}),
        ),
        tool(
            "save_preset",
            "Save preset",
            json!({"readOnlyHint": false, "destructiveHint": true, "idempotentHint": true}),
            "Saves a reusable preset that also appears in Enki's Presets panel. Takes the look from a photo's current edits, from changes, or from both (changes on top).",
            &["name"],
            json!({
                "name": {"type": "string"},
                "path": about(photo(), "Photo whose current edits to save"),
                "changes": {"type": "object", "description": "Settings of the look, in the same format as the changes input of edit_photo"},
                "include": about(
                    list(choice(&CATEGORIES), 1, CATEGORIES.len()),
                    "Groups the preset sets. Default: all except masks, heals, and geometry. Applying a preset replaces these groups completely.",
                ),
                "overwrite": {"type": "boolean", "description": "Replace a saved preset of the same name"},
            }),
        ),
        tool(
            "export_photo",
            "Export photo",
            json!({"readOnlyHint": false, "destructiveHint": true, "idempotentHint": true}),
            "Writes the edited photo to a new full-quality file.",
            &["path", "output"],
            json!({
                "path": photo(),
                "output": {"type": "string", "description": "Full path of the new file, ending in .jpg, .png, .webp, or .tif"},
                "quality": {"type": "integer", "minimum": 50, "maximum": 100, "description": "JPEG quality (default 92)"},
                "long_edge": {"type": "integer", "minimum": 16, "maximum": 60000, "description": "Shrink to this many pixels"},
                "sixteen_bit": {"type": "boolean", "description": "PNG and TIFF only"},
                "display_p3": {"type": "boolean"},
                "keep_exif": {"type": "boolean", "description": "Default true"},
                "overwrite": {"type": "boolean", "description": "Replace the output file if it exists"},
            }),
        ),
    ])
}

/// Checks `value` against the subset of JSON Schema used above. `null` may reset any of `changes`.
pub fn check(schema: &Value, value: &Value, at: &str) -> Result<(), String> {
    if value.is_null() && at.starts_with("changes") && !at.contains('[') {
        return Ok(());
    }
    let here = if at.is_empty() { "input" } else { at };
    let fail = |want: String| Err(format!("{here}: expected {want}, got {value}"));
    match schema["type"].as_str().unwrap_or_default() {
        "object" => {
            let Some(map) = value.as_object() else {
                return fail("an object".into());
            };
            let props = schema["properties"].as_object();
            for (key, v) in map.iter().filter(|_| props.is_some()) {
                let Some(sub) = props.and_then(|p| p.get(key)) else {
                    let known: Vec<_> = props.into_iter().flat_map(|p| p.keys()).cloned().collect();
                    return Err(format!(
                        "{here}: unknown setting '{key}' (use {})",
                        known.join(", ")
                    ));
                };
                let path = if at.is_empty() {
                    key.clone()
                } else {
                    format!("{at}.{key}")
                };
                check(sub, v, &path)?;
            }
            let required = schema["required"].as_array().into_iter().flatten();
            for key in required.filter_map(Value::as_str) {
                if !map.contains_key(key) {
                    return Err(format!("{here}: {key} is required"));
                }
            }
            Ok(())
        }
        "array" => {
            let Some(items) = value.as_array() else {
                return fail("a list".into());
            };
            let bound = |k: &str| schema[k].as_u64().unwrap_or_default() as usize;
            let (lo, hi) = (bound("minItems"), bound("maxItems"));
            if items.len() < lo || items.len() > hi {
                let want = if lo == hi {
                    format!("{lo}")
                } else {
                    format!("{lo} to {hi}")
                };
                return Err(format!(
                    "{here}: expected {want} items, got {}",
                    items.len()
                ));
            }
            for (i, v) in items.iter().enumerate() {
                check(&schema["items"], v, &format!("{here}[{i}]"))?;
            }
            Ok(())
        }
        kind @ ("number" | "integer") => {
            let (lo, hi) = (&schema["minimum"], &schema["maximum"]);
            let whole = kind == "number" || value.is_u64() || value.is_i64();
            let inside = |v: f64| {
                v >= lo.as_f64().unwrap_or(f64::MIN) && v <= hi.as_f64().unwrap_or(f64::MAX)
            };
            match value.as_f64() {
                Some(v) if whole && inside(v) => Ok(()),
                _ => fail(format!("a {kind} from {lo} to {hi}")),
            }
        }
        "boolean" if !value.is_boolean() => fail("true or false".into()),
        "string" => match (value.as_str(), schema["enum"].as_array()) {
            (None, _) => fail("text".into()),
            (Some(_), Some(options)) if !options.contains(value) => {
                fail(format!("one of {}", schema["enum"]))
            }
            _ => Ok(()),
        },
        _ => Ok(()),
    }
}
