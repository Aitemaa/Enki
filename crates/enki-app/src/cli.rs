//! Headless commands: benchmarks, UI screenshots, and exports.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use enki_codec::recipe_io::{
    load_cube_lut, load_photo_record, photo_record_from_json, preset_from_json,
};
use enki_codec::{
    DecodedImage, EncodePixels, ExportFormat, ExportOptions, INCOMPLETE, decode_image,
    encode_image, expand_name_template, generate_demo_image, list_sibling_images,
    unique_export_path,
};
use enki_core::curve::CurvePoint;
use enki_core::local::{BrushStroke, HealSpot, Mask, MaskComponent, MaskOp, MaskShape, PointColor};
use enki_core::lut::{BuiltinLut, Lut3D};
use enki_core::preset::{Preset, builtin_presets, find_builtin_preset};
use enki_core::recipe::{ColorWheel, EditRecipe, HslChannel};
use enki_core::theme::ThemeMode;
use enki_engine::{
    ExportSettings, RenderCache, RenderFlags, WorkingImage, bake_cube_lut, render_export,
    render_preview,
};
use enki_ui::library::{load_lut_for_recipe, working_from, write_export};
use enki_ui::render::UiRenderer;
use enki_ui::state::DarkroomState;

use crate::args::{ExportArgs, ScreenshotArgs};
use crate::theme::detect_theme_mode;

/// Prints one line; a closed pipe is not an error worth a panic.
fn say(line: &str) {
    let _ = writeln!(std::io::stdout(), "{line}");
}

fn load_or_demo(input: &str) -> Result<DecodedImage, String> {
    if input == "demo" {
        Ok(generate_demo_image(3000, 2000))
    } else {
        decode_image(Path::new(input))
    }
}

/// Current and peak resident memory in KiB.
fn memory_kib() -> (u64, u64) {
    #[cfg(target_os = "linux")]
    {
        let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
        let field = |name: &str| {
            let line = status.lines().find_map(|l| l.strip_prefix(name))?;
            line.split_whitespace().next()?.parse().ok()
        };
        (field("VmRSS:").unwrap_or(0), field("VmHWM:").unwrap_or(0))
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        // SAFETY: an all-zero `PROCESS_MEMORY_COUNTERS` is valid plain data.
        let mut c: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        // SAFETY: the pseudo-handle is always valid and `c.cb` holds the struct size.
        let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
        if ok == 0 {
            return (0, 0);
        }
        (
            c.WorkingSetSize as u64 / 1024,
            c.PeakWorkingSetSize as u64 / 1024,
        )
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        (0, 0)
    }
}

fn ms(start: Instant) -> f64 {
    round2(start.elapsed().as_secs_f64() * 1000.0)
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Fastest of several runs, which is the least disturbed by other work on the machine.
fn best_ms(runs: usize, mut f: impl FnMut()) -> f64 {
    let time = |_| {
        let t = Instant::now();
        f();
        ms(t)
    };
    (0..runs).map(time).fold(f64::MAX, f64::min)
}

pub fn run_bench_startup(input: &str, process_start: Instant) -> Result<(), String> {
    let t = Instant::now();
    let decoded = load_or_demo(input)?;
    let decode_ms = ms(t);
    let (w, h) = (decoded.metadata.width, decoded.metadata.height);

    let t = Instant::now();
    let mut working = working_from(decoded);
    let proxy_ms = ms(t);

    let t = Instant::now();
    let mut cache = RenderCache::default();
    let recipe = EditRecipe::default();
    let frame = render_preview(
        &mut working,
        &recipe,
        None,
        RenderFlags::default(),
        &mut cache,
    );
    let preview_ms = ms(t);
    let total_ms = ms(process_start);
    let (rss, peak) = memory_kib();
    let report = serde_json::json!({
        "input": input,
        "source": format!("{w}x{h}"),
        "preview": format!("{}x{}", frame.width, frame.height),
        "decode_ms": decode_ms,
        "proxy_build_ms": proxy_ms,
        "first_preview_ms": preview_ms,
        "total_ready_ms": total_ms,
        "working_mb": round2(working.memory_bytes() as f64 / 1_048_576.0),
        "rss_mb": round2(rss as f64 / 1024.0),
        "peak_rss_mb": round2(peak as f64 / 1024.0),
    });
    say(&serde_json::to_string_pretty(&report).unwrap_or_default());
    Ok(())
}

pub fn run_bench_pipeline(
    input: &str,
    preset: Option<&str>,
    lut: Option<&Path>,
) -> Result<(), String> {
    let mut working = working_from(load_or_demo(input)?);
    let lut = match lut {
        Some(p) => load_cube_lut(p)?,
        None => Lut3D::builtin(BuiltinLut::KodakWarm),
    };
    let tone = match preset {
        Some(name) => find_preset(name)?.recipe,
        None => EditRecipe {
            lut: enki_core::recipe::LutParams {
                name: Some("Bench".to_string()),
                intensity: 80.0,
                ..Default::default()
            },
            ..demo_recipe("grading-demo").unwrap_or_default()
        },
    };
    let mut spatial = tone.clone();
    spatial.effects.clarity = 30.0;
    spatial.effects.texture = 20.0;
    spatial.effects.dehaze = 15.0;
    spatial.detail.sharpen_amount = 60.0;

    let mut cache = RenderCache::default();
    let mut step = 0.0;
    let mut drag = |recipe: &EditRecipe, fast_drag: bool| {
        let flags = RenderFlags {
            fast_drag,
            ..Default::default()
        };
        let _ = render_preview(&mut working, recipe, Some(&lut), flags, &mut cache);
        best_ms(9, || {
            step += 0.01;
            let mut r = recipe.clone();
            r.light.exposure += step;
            let _ = render_preview(&mut working, &r, Some(&lut), flags, &mut cache);
        })
    };
    let tone_fast = drag(&tone, true);
    let tone_full = drag(&tone, false);
    let spatial_fast = drag(&spatial, true);
    let spatial_full = drag(&spatial, false);

    let settings = ExportSettings {
        max_long_edge: None,
        sixteen_bit: false,
        gamut: enki_engine::OutputGamut::Srgb,
    };
    let export_ms = best_ms(2, || {
        let _ = render_export(&mut working, &tone, Some(&lut), settings);
    });
    let bake_ms = best_ms(3, || {
        let _ = bake_cube_lut("Bench", 33, &tone, Some(&lut));
    });

    let mut state = DarkroomState::new(ThemeMode::Dark);
    state.open_demo(1600, 1066);
    let mut ui = UiRenderer::new();
    let mut frame = vec![0u8; 1440 * 900 * 4];
    let ui_ms = best_ms(9, || {
        ui.render_into_bgra8(&mut frame, 1440, 900, 1.0, &mut state)
    });

    let report = serde_json::json!({
        "source": format!("{}x{}", working.width(), working.height()),
        "proxy": format!("{}x{}", working.proxy.width, working.proxy.height),
        "tone_color_drag_ms": tone_fast,
        "tone_color_full_ms": tone_full,
        "spatial_drag_ms": spatial_fast,
        "spatial_full_ms": spatial_full,
        "ui_frame_1440x900_ms": ui_ms,
        "full_res_render_ms": export_ms,
        "bake_33_cube_lut_ms": bake_ms,
    });
    say(&serde_json::to_string_pretty(&report).unwrap_or_default());
    Ok(())
}

/// A built-in preset by name, or a `.enki-preset.json` file.
fn find_preset(name: &str) -> Result<Preset, String> {
    let path = Path::new(name);
    if path.is_file() {
        let text = fs::read_to_string(path).map_err(|e| format!("cannot read '{name}': {e}"))?;
        return preset_from_json(&text);
    }
    find_builtin_preset(name).ok_or_else(|| {
        let ids: Vec<_> = builtin_presets().into_iter().map(|p| p.id).collect();
        format!("unknown preset '{name}' (built-ins: {})", ids.join(", "))
    })
}

/// Showcase edits for documentation screenshots of the demo photo.
fn demo_recipe(name: &str) -> Option<EditRecipe> {
    let mut r = EditRecipe::default();
    match name {
        "editorial" => {
            r.light.exposure = 0.35;
            r.light.contrast = 18.0;
            r.light.highlights = -38.0;
            r.light.shadows = 28.0;
            r.light.whites = 12.0;
            r.light.blacks = -10.0;
            r.color.temp = 16.0;
            r.color.vibrance = 22.0;
            r.hsl.bands[HslChannel::Orange.index()].saturation = 18.0;
            r.hsl.bands[HslChannel::Blue.index()].hue = -18.0;
            r.hsl.bands[HslChannel::Blue.index()].luminance = -14.0;
        }
        "curve-demo" => {
            r.light.exposure = 0.2;
            r.light.highlights = -28.0;
            r.curves.master = vec![
                CurvePoint::new(0.0, 0.04),
                CurvePoint::new(0.25, 0.21),
                CurvePoint::new(0.75, 0.79),
                CurvePoint::new(1.0, 1.0),
            ];
            r.curves.blue = vec![
                CurvePoint::new(0.0, 0.06),
                CurvePoint::new(0.5, 0.5),
                CurvePoint::new(1.0, 0.96),
            ];
        }
        "grading-demo" => {
            r.light.exposure = 0.18;
            r.light.contrast = 14.0;
            r.grading.shadows = ColorWheel::new(212.0, 38.0, -6.0);
            r.grading.midtones = ColorWheel::new(36.0, 20.0, 0.0);
            r.grading.highlights = ColorWheel::new(44.0, 34.0, 8.0);
            r.grading.blending = 58.0;
            r.grading.balance = 10.0;
        }
        "effects-demo" => {
            r.effects.clarity = 24.0;
            r.effects.dehaze = 12.0;
            r.effects.vignette_amount = -38.0;
            r.effects.grain_amount = 28.0;
        }
        "crop-demo" => {
            r.geometry.straighten_deg = 2.4;
            r.geometry.crop.x = 0.12;
            r.geometry.crop.y = 0.08;
            r.geometry.crop.w = 0.74;
            r.geometry.crop.h = 0.8;
        }
        "point-demo" => {
            let mut p = PointColor::new([0.55, -0.03, -0.12]);
            p.hue = -30.0;
            p.sat = 24.0;
            r.point_colors.push(p);
            r.point_colors.push(PointColor::new([0.75, 0.08, 0.12]));
        }
        "masking-demo" => {
            let sky = MaskShape::Linear {
                from: [0.5, 0.1],
                to: [0.5, 0.42],
            };
            let mut m = Mask::new("Sky".to_string(), sky);
            m.sliders.exposure = -0.8;
            m.sliders.dehaze = 20.0;
            r.masks.push(m);
            let sun = MaskShape::Radial {
                center: [0.64, 0.29],
                radius: [0.17, 0.13],
                angle_deg: 0.0,
                feather: 60.0,
            };
            let mut m = Mask::new("Sun glow".to_string(), sun);
            m.sliders.exposure = 0.6;
            m.sliders.temp = 24.0;
            m.components.push(MaskComponent {
                op: MaskOp::Subtract,
                invert: false,
                shape: MaskShape::Brush {
                    strokes: vec![BrushStroke {
                        points: vec![[0.6, 0.4], [0.7, 0.4]],
                        radius: 0.03,
                        feather: 60.0,
                        flow: 100.0,
                        erase: false,
                    }],
                },
            });
            r.masks.push(m);
        }
        "heal-demo" => r.heals.push(HealSpot {
            clone_mode: false,
            points: vec![[0.42, 0.2]],
            offset: [0.09, -0.03],
            radius: 0.025,
            feather: 50.0,
            opacity: 100.0,
        }),
        _ => return None,
    }
    Some(r)
}

pub fn run_screenshot(args: &ScreenshotArgs) -> Result<(), String> {
    let mut state = DarkroomState::new(args.theme.unwrap_or_else(detect_theme_mode));
    if args.input == "demo" {
        state.open_demo(1600, 1066);
    } else {
        state.open_path(Path::new(&args.input))?;
        if let Some(e) = state.error_message.take() {
            return Err(e);
        }
    }
    state.current_path = None;
    match args.preset.as_deref() {
        None => {}
        Some(name) => match demo_recipe(name) {
            Some(r) => {
                state.edit(|cur| *cur = r);
            }
            None => state.apply_preset(&find_preset(name)?),
        },
    }
    if let Some(kind) = args.builtin_lut {
        state.apply_builtin_lut(kind);
    } else if let Some(p) = &args.lut {
        state.load_lut_file(p)?;
    }
    if args.filmstrip && state.filmstrip.len() < 2 {
        state.populate_demo_filmstrip();
    }
    state.show_filmstrip = args.filmstrip;

    state.enter_tool(args.panel.tool);
    state.light_subtab = args.panel.light;
    state.color_subtab = args.panel.color;
    state.show_export_modal = args.panel.export;
    state.show_shortcuts = args.panel.shortcuts;
    state.selected_mask = state.recipe.masks.len().checked_sub(1);
    state.selected_heal = state.recipe.heals.len().checked_sub(1);
    state.split_wipe = args.split.then_some(0.5);
    state.toast = None;
    state.invalidate(false);

    let mut renderer = UiRenderer::new();
    let mut shot = |s: &mut DarkroomState| {
        renderer.render_offscreen_rgba8(args.width, args.height, args.scale, s)
    };
    let mut rgba = shot(&mut state);
    if args.actual_size {
        state.toggle_zoom();
        rgba = shot(&mut state);
    }
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let options = ExportOptions {
        format: ExportFormat::Png,
        ..Default::default()
    };
    let pixels = EncodePixels::Rgb8(&rgb);
    encode_image(&args.output, args.width, args.height, pixels, &options, &[])?;
    say(&format!(
        "Rendered {}x{} -> {}",
        args.width,
        args.height,
        args.output.display()
    ));
    Ok(())
}

/// Recipe and LUT for one CLI export after applying every override.
fn resolve_look(
    args: &ExportArgs,
    saved: EditRecipe,
) -> Result<(EditRecipe, Option<Lut3D>), String> {
    let mut recipe = match &args.recipe {
        Some(p) => {
            let text = fs::read_to_string(p)
                .map_err(|e| format!("cannot read recipe '{}': {e}", p.display()))?;
            photo_record_from_json(&text)?.recipe
        }
        None => saved,
    };
    if let Some(name) = &args.preset {
        let p = find_preset(name)?;
        recipe.apply_from(&p.recipe, p.mask);
    }
    if let Some(v) = args.lut_intensity {
        recipe.lut.intensity = v;
    }
    let lut = match &args.lut {
        Some(p) => {
            let lut = load_cube_lut(p)?;
            recipe.lut.name = Some(lut.title.clone());
            Some(lut)
        }
        None => load_lut_for_recipe(&recipe)?,
    };
    Ok((recipe, lut))
}

pub fn same_file(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

pub fn run_export(args: &ExportArgs) -> Result<(), String> {
    if same_file(&args.input, &args.output) {
        return Err("the output would overwrite the original photo".to_string());
    }
    let saved = load_photo_record(&args.input).unwrap_or_default().recipe;
    let (recipe, lut) = resolve_look(args, saved)?;
    let mut decoded = load_or_demo(&args.input.to_string_lossy())?;
    if decoded.metadata.incomplete {
        return Err(format!(
            "{INCOMPLETE} Open it in Enki to export what is left."
        ));
    }
    let exif = std::mem::take(&mut decoded.metadata.exif);
    let mut image = working_from(decoded);
    let lut = lut.as_ref();
    let to = |_| args.output.clone();
    let (path, w, h) = write_export(&mut image, &exif, &recipe, lut, &args.options, to)?;
    say(&format!("Exported {w}x{h} -> {}", path.display()));
    Ok(())
}

pub fn run_batch_export(args: &ExportArgs) -> Result<(), String> {
    if !args.input.is_dir() {
        return Err(format!("'{}' is not a folder", args.input.display()));
    }
    let photos = list_sibling_images(&args.input);
    if photos.is_empty() {
        return Err(format!("no photos found in '{}'", args.input.display()));
    }
    let start = Instant::now();
    let (mut written, mut skipped, mut failed) = (0, 0, 0);
    let one = |path: &PathBuf, seq: usize, mut image: WorkingImage, exif: Vec<u8>| {
        let record = load_photo_record(path).unwrap_or_default();
        let (recipe, lut) = resolve_look(args, record.recipe)?;
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let o = &args.options;
        write_export(&mut image, &exif, &recipe, lut.as_ref(), o, |size| {
            let name = expand_name_template(&o.name_template, &stem, seq, size, record.rating);
            unique_export_path(&args.output, &name, o.format.extension())
        })
    };
    for path in &photos {
        if args.picked_only && load_photo_record(path).is_none_or(|r| r.flag <= 0) {
            skipped += 1;
            continue;
        }
        let result = decode_image(path).and_then(|mut d| {
            if d.metadata.incomplete {
                return Err(INCOMPLETE.to_string());
            }
            let exif = std::mem::take(&mut d.metadata.exif);
            one(path, written + 1, working_from(d), exif)
        });
        match result {
            Ok((out, w, h)) => {
                written += 1;
                say(&format!("{w}x{h} {}", out.display()));
            }
            Err(e) => {
                failed += 1;
                eprintln!("failed: {}: {e}", path.display());
            }
        }
    }
    say(&format!(
        "Exported {written}, skipped {skipped}, failed {failed} in {:.1} s",
        start.elapsed().as_secs_f64()
    ));
    if failed > 0 {
        return Err(format!("{failed} photo(s) could not be exported"));
    }
    Ok(())
}
