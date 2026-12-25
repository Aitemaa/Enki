//! Import and export of basic Lightroom develop settings (`crs:` tags) in `.xmp` sidecars.

use enki_core::curve::{CurveChannel, CurvePoint, default_curve_points};
use enki_core::recipe::{ColorWheel, CropRect, EditRecipe, HslChannel};

/// Reads a numeric field and writes it back, sharing one tag table for both directions.
struct Tag {
    name: &'static str,
    signed: bool,
    slot: fn(&mut EditRecipe) -> &mut f32,
}

macro_rules! tags {
    ($($name:literal $signed:literal $($path:ident).+;)*) => {
        &[$(Tag { name: $name, signed: $signed, slot: |r| &mut r.$($path).+ },)*]
    };
}

const TAGS: &[Tag] = tags![
    "Exposure2012" true light.exposure;
    "Contrast2012" true light.contrast;
    "Highlights2012" true light.highlights;
    "Shadows2012" true light.shadows;
    "Whites2012" true light.whites;
    "Blacks2012" true light.blacks;
    "IncrementalTemperature" true color.temp;
    "IncrementalTint" true color.tint;
    "Vibrance" true color.vibrance;
    "Saturation" true color.saturation;
    "Texture" true effects.texture;
    "Clarity2012" true effects.clarity;
    "Dehaze" true effects.dehaze;
    "PostCropVignetteAmount" true effects.vignette_amount;
    "PostCropVignetteMidpoint" false effects.vignette_midpoint;
    "PostCropVignetteFeather" false effects.vignette_feather;
    "PostCropVignetteRoundness" true effects.vignette_roundness;
    "PostCropVignetteHighlightContrast" false effects.vignette_highlights;
    "GrainAmount" false effects.grain_amount;
    "GrainSize" false effects.grain_size;
    "GrainFrequency" false effects.grain_roughness;
    "Sharpness" false detail.sharpen_amount;
    "SharpenRadius" true detail.sharpen_radius;
    "SharpenDetail" false detail.sharpen_detail;
    "SharpenEdgeMasking" false detail.sharpen_masking;
    "LuminanceSmoothing" false detail.nr_luma;
    "LuminanceNoiseReductionDetail" false detail.nr_luma_detail;
    "LuminanceNoiseReductionContrast" false detail.nr_luma_contrast;
    "ColorNoiseReduction" false detail.nr_color;
    "ColorNoiseReductionDetail" false detail.nr_color_detail;
    "ColorNoiseReductionSmoothness" false detail.nr_color_smooth;
    "ParametricHighlights" true curves.parametric.highlights;
    "ParametricLights" true curves.parametric.lights;
    "ParametricDarks" true curves.parametric.darks;
    "ParametricShadows" true curves.parametric.shadows;
    "PerspectiveVertical" true geometry.perspective.vertical;
    "PerspectiveHorizontal" true geometry.perspective.horizontal;
    "PerspectiveAspect" true geometry.perspective.aspect;
    "PerspectiveScale" false geometry.perspective.scale;
    "PerspectiveX" true geometry.perspective.offset_x;
    "PerspectiveY" true geometry.perspective.offset_y;
    "LensManualDistortionAmount" true optics.distortion;
    "VignetteAmount" true optics.vignette;
    "VignetteMidpoint" false optics.vignette_midpoint;
];

const CURVES: [(&str, CurveChannel); 4] = [
    ("ToneCurvePV2012", CurveChannel::Master),
    ("ToneCurvePV2012Red", CurveChannel::Red),
    ("ToneCurvePV2012Green", CurveChannel::Green),
    ("ToneCurvePV2012Blue", CurveChannel::Blue),
];

const WHEELS: [(&str, &str, &str); 4] = [
    (
        "SplitToningShadowHue",
        "SplitToningShadowSaturation",
        "ColorGradeShadowLum",
    ),
    (
        "ColorGradeMidtoneHue",
        "ColorGradeMidtoneSat",
        "ColorGradeMidtoneLum",
    ),
    (
        "SplitToningHighlightHue",
        "SplitToningHighlightSaturation",
        "ColorGradeHighlightLum",
    ),
    (
        "ColorGradeGlobalHue",
        "ColorGradeGlobalSat",
        "ColorGradeGlobalLum",
    ),
];

fn num(v: f32, signed: bool) -> String {
    let v = (v * 100.0).round() / 100.0;
    if signed && v > 0.0 {
        format!("+{v}")
    } else {
        format!("{v}")
    }
}

/// Serializes the subset of `recipe` that Lightroom understands, plus the star rating.
pub fn to_xmp(recipe: &EditRecipe, rating: u8) -> String {
    let mut r = recipe.clone();
    let mut attrs: Vec<(String, String)> = TAGS
        .iter()
        .map(|t| (t.name.to_string(), num(*(t.slot)(&mut r), t.signed)))
        .collect();
    for ch in HslChannel::ALL {
        let b = r.hsl.bands[ch.index()];
        let n = ch.label();
        attrs.push((format!("HueAdjustment{n}"), num(b.hue, true)));
        attrs.push((format!("SaturationAdjustment{n}"), num(b.saturation, true)));
        attrs.push((format!("LuminanceAdjustment{n}"), num(b.luminance, true)));
        if r.hsl.bw_mix {
            attrs.push((format!("GrayMixer{n}"), num(b.luminance, true)));
        }
    }
    let g = &r.grading;
    for ((h, s, l), w) in WHEELS
        .iter()
        .zip([g.shadows, g.midtones, g.highlights, g.global])
    {
        attrs.push((h.to_string(), num(w.hue.round(), false)));
        attrs.push((s.to_string(), num(w.sat.round(), false)));
        attrs.push((l.to_string(), num(w.lum.round(), true)));
    }
    attrs.push(("ColorGradeBlending".into(), num(g.blending, false)));
    attrs.push(("SplitToningBalance".into(), num(g.balance, true)));
    for (name, v) in ["Shadow", "Midtone", "Highlight"]
        .iter()
        .zip(r.curves.parametric.splits)
    {
        attrs.push((
            format!("Parametric{name}Split"),
            num((v * 100.0).round(), false),
        ));
    }
    attrs.push(("ConvertToGrayscale".into(), title_bool(r.hsl.bw_mix)));
    let c = r.geometry.crop;
    let cropped = !c.is_full() || r.geometry.straighten_deg != 0.0;
    attrs.push(("HasCrop".into(), title_bool(cropped)));
    if cropped {
        for (n, v) in [
            ("CropLeft", c.x),
            ("CropTop", c.y),
            ("CropRight", c.x + c.w),
            ("CropBottom", c.y + c.h),
            ("CropAngle", r.geometry.straighten_deg),
        ] {
            attrs.push((n.into(), format!("{v:.6}")));
        }
    }

    let mut out = String::from(
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  <rdf:Description rdf:about=\"\"\n    xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"\n    xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\"\n",
    );
    out.push_str(&format!(
        "   xmp:Rating=\"{rating}\"\n   crs:Version=\"15.0\"\n   crs:ProcessVersion=\"11.0\"\n   crs:HasSettings=\"True\""
    ));
    for (k, v) in attrs {
        out.push_str(&format!("\n   crs:{k}=\"{v}\""));
    }
    out.push_str(">\n");
    for (name, ch) in CURVES {
        out.push_str(&format!("   <crs:{name}>\n    <rdf:Seq>\n"));
        for p in r.curves.points(ch) {
            let q = |v: f32| (v * 255.0).round() as u32;
            out.push_str(&format!("     <rdf:li>{}, {}</rdf:li>\n", q(p.x), q(p.y)));
        }
        out.push_str(&format!("    </rdf:Seq>\n   </crs:{name}>\n"));
    }
    out.push_str("  </rdf:Description>\n </rdf:RDF>\n</x:xmpmeta>\n");
    out
}

fn title_bool(v: bool) -> String {
    if v { "True" } else { "False" }.to_string()
}

/// Removes nested structures whose own `crs:` tags must not leak into the photo's settings.
fn without_nested(text: &str) -> String {
    let mut out = text.to_string();
    for name in [
        "crs:Look",
        "crs:MaskGroupBasedCorrections",
        "crs:GradientBasedCorrections",
        "crs:CircularGradientBasedCorrections",
        "crs:PaintBasedCorrections",
        "crs:RetouchAreas",
    ] {
        let (open, close) = (format!("<{name}>"), format!("</{name}>"));
        while let Some(a) = out.find(&open) {
            let end = out[a..]
                .find(&close)
                .map_or(out.len(), |b| a + b + close.len());
            out.replace_range(a..end, "");
        }
    }
    out
}

fn value<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    for quote in ['"', '\''] {
        let key = format!("{name}={quote}");
        if let Some(a) = text.find(&key).map(|a| a + key.len()) {
            return text[a..].split(quote).next();
        }
    }
    let open = format!("<{name}>");
    let a = text.find(&open)? + open.len();
    text[a..].split('<').next()
}

/// Applies recognized develop tags on top of a neutral recipe; returns it with the star rating.
pub fn from_xmp(text: &str) -> Result<(EditRecipe, Option<u8>), String> {
    if !text.contains("camera-raw-settings") && !text.contains("xap/1.0") {
        return Err("This file has no Lightroom develop settings.".to_string());
    }
    let text = without_nested(text);
    let field = |name: &str| -> Option<f32> {
        let v: f32 = value(&text, &format!("crs:{name}"))?.trim().parse().ok()?;
        v.is_finite().then_some(v)
    };
    let truthy = |name: &str| {
        value(&text, &format!("crs:{name}")).is_some_and(|v| v.eq_ignore_ascii_case("true"))
    };
    let mut r = EditRecipe::default();
    for t in TAGS {
        if let Some(v) = field(t.name) {
            *(t.slot)(&mut r) = v;
        }
    }
    if let Some(k) = field("Temperature").filter(|k| *k > 0.0) {
        r.color.temp = (k / 5500.0).log2() / 1.45 * 100.0;
        r.color.tint = field("Tint").unwrap_or(0.0) / 1.5;
    }
    r.hsl.bw_mix = truthy("ConvertToGrayscale");
    for ch in HslChannel::ALL {
        let n = ch.label();
        let b = &mut r.hsl.bands[ch.index()];
        b.hue = field(&format!("HueAdjustment{n}")).unwrap_or(0.0);
        b.saturation = field(&format!("SaturationAdjustment{n}")).unwrap_or(0.0);
        b.luminance = field(&format!("LuminanceAdjustment{n}")).unwrap_or(0.0);
        if r.hsl.bw_mix {
            b.luminance = field(&format!("GrayMixer{n}")).unwrap_or(b.luminance);
        }
    }
    let wheel = |(h, s, l): (&str, &str, &str)| {
        ColorWheel::new(
            field(h).unwrap_or(0.0),
            field(s).unwrap_or(0.0),
            field(l).unwrap_or(0.0),
        )
    };
    r.grading.shadows = wheel(WHEELS[0]);
    r.grading.midtones = wheel(WHEELS[1]);
    r.grading.highlights = wheel(WHEELS[2]);
    r.grading.global = wheel(WHEELS[3]);
    r.grading.blending = field("ColorGradeBlending").unwrap_or(50.0);
    r.grading.balance = field("SplitToningBalance").unwrap_or(0.0);
    for (name, slot) in ["Shadow", "Midtone", "Highlight"]
        .iter()
        .zip(&mut r.curves.parametric.splits)
    {
        if let Some(v) = field(&format!("Parametric{name}Split")) {
            *slot = v / 100.0;
        }
    }
    for (name, ch) in CURVES {
        *r.curves.points_mut(ch) = curve(&text, name).unwrap_or_else(default_curve_points);
    }
    if truthy("HasCrop") {
        let (x, y) = (
            field("CropLeft").unwrap_or(0.0),
            field("CropTop").unwrap_or(0.0),
        );
        r.geometry.crop = CropRect {
            x,
            y,
            w: field("CropRight").unwrap_or(1.0) - x,
            h: field("CropBottom").unwrap_or(1.0) - y,
        };
        r.geometry.straighten_deg = field("CropAngle").unwrap_or(0.0);
    }
    r.clamp_in_place();
    let rating = value(&text, "xmp:Rating")
        .and_then(|v| v.trim().parse::<i32>().ok())
        .map(|v| v.clamp(0, 5) as u8);
    Ok((r, rating))
}

fn curve(text: &str, name: &str) -> Option<Vec<CurvePoint>> {
    let open = format!("<crs:{name}>");
    let a = text.find(&open)? + open.len();
    let body = &text[a..a + text[a..].find(&format!("</crs:{name}>"))?];
    let pts: Vec<CurvePoint> = body
        .split("<rdf:li>")
        .skip(1)
        .filter_map(|p| {
            let (x, y) = p.split('<').next()?.split_once(',')?;
            let q = |s: &str| s.trim().parse::<f32>().ok().filter(|v| v.is_finite());
            Some(CurvePoint::new(q(x)? / 255.0, q(y)? / 255.0))
        })
        .collect();
    (pts.len() >= 2).then_some(pts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exported_xmp_imports_back() {
        let mut r = EditRecipe::default();
        r.light.exposure = 0.75;
        r.light.highlights = -40.0;
        r.color.temp = 12.0;
        r.effects.clarity = 18.0;
        r.detail.sharpen_amount = 55.0;
        r.hsl.bands[HslChannel::Aqua.index()].hue = -22.0;
        r.grading.shadows = ColorWheel::new(210.0, 30.0, -5.0);
        r.curves
            .insert_point(CurveChannel::Master, 64.0 / 255.0, 50.0 / 255.0);
        r.geometry.crop = CropRect {
            x: 0.1,
            y: 0.05,
            w: 0.8,
            h: 0.75,
        };
        r.geometry.straighten_deg = -2.5;
        let (back, rating) = from_xmp(&to_xmp(&r, 4)).unwrap();
        assert_eq!(rating, Some(4));
        assert_eq!(back.light, r.light);
        assert_eq!(back.hsl, r.hsl);
        assert_eq!(back.grading, r.grading);
        assert_eq!(back.detail, r.detail);
        assert_eq!(back.effects, r.effects);
        assert!((back.geometry.crop.w - 0.8).abs() < 1e-4);
        assert!((back.curves.master[1].y - 50.0 / 255.0).abs() < 1e-4);
    }

    #[test]
    fn element_syntax_nested_looks_and_bad_numbers_are_handled() {
        let text = r#"<x xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/">
            <crs:Look><crs:Exposure2012>+3.0</crs:Exposure2012></crs:Look>
            <crs:Exposure2012>+0.50</crs:Exposure2012>
            <crs:Contrast2012>nan</crs:Contrast2012>
            <crs:Temperature>5500</crs:Temperature></x>"#;
        let (r, rating) = from_xmp(text).unwrap();
        assert_eq!(r.light.exposure, 0.5);
        assert_eq!(r.light.contrast, 0.0);
        assert_eq!(r.color.temp, 0.0);
        assert_eq!(rating, None);
        assert!(from_xmp("hello").is_err());
    }
}
