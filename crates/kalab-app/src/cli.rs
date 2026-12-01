//! Headless CLI runners: `--bench-startup`, `--bench-pipeline`, `--screenshot`, `--export`, and `--batch-export`.

use std::fs;
use std::path::Path;
use std::time::Instant;

use kalab_codec::recipe_io::{
    load_cube_lut, load_photo_record, load_recipe_for_photo, recipe_from_json,
};
use kalab_codec::{
    DecodedImage, ExportFormat, ExportOptions, ImageFormat, SourcePixels, decode_image,
    encode_image, generate_demo_image,
};
use kalab_core::curve::CurvePoint;
use kalab_core::lut::{BuiltinLut, Lut3D};
use kalab_core::preset::find_builtin_preset;
use kalab_core::recipe::{EditRecipe, HslChannel};
use kalab_core::theme::ThemeMode;
use kalab_engine::{RenderFlags, WorkingImage, bake_cube_lut, render_export, render_preview};
use kalab_ui::render::UiRenderer;
use kalab_ui::state::{ColorSubTab, CurvePreset, DarkroomState, GradingViewMode, LightSubTab};

use crate::args::{BatchExportArgs, ExportArgs, ScreenshotArgs};
use crate::theme::detect_theme_mode;

fn load_or_demo(input: &str, demo_w: u32, demo_h: u32) -> Result<DecodedImage, String> {
    if input.eq_ignore_ascii_case("demo") {
        Ok(generate_demo_image(demo_w, demo_h))
    } else {
        decode_image(Path::new(input))
    }
}

/// Measures current process private RAM / RSS in KiB.
pub fn current_rss_kib() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let status = fs::read_to_string("/proc/self/status").ok()?;
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:") {
                let kb = rest.split_whitespace().next()?.parse::<u64>().ok()?;
                return Some(kb);
            }
        }
        None
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        // SAFETY: `GetCurrentProcess` returns a pseudo-handle; `counters` is properly sized.
        let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
        if ok != 0 {
            Some((counters.WorkingSetSize as u64) / 1024)
        } else {
            None
        }
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        None
    }
}

pub fn run_bench_startup(input: &str, process_start: Instant) -> Result<(), String> {
    let t_decode = Instant::now();
    let decoded = load_or_demo(input, 3000, 2000)?;
    let decode_ms = t_decode.elapsed().as_secs_f64() * 1000.0;

    let SourcePixels::Rgba8(rgba) = decoded.pixels else {
        return Err("unsupported source format".to_string());
    };
    let w = decoded.metadata.width;
    let h = decoded.metadata.height;

    let t_proxy = Instant::now();
    let working = WorkingImage::from_rgba8(w, h, rgba);
    let proxy_ms = t_proxy.elapsed().as_secs_f64() * 1000.0;

    let t_render = Instant::now();
    let mut recipe = EditRecipe::default();
    recipe.light.exposure = 0.25;
    recipe.light.contrast = 14.0;
    let _frame = render_preview(&working, &recipe, None, RenderFlags::default());
    let first_render_ms = t_render.elapsed().as_secs_f64() * 1000.0;

    let total_ms = process_start.elapsed().as_secs_f64() * 1000.0;
    let rss_kib = current_rss_kib().unwrap_or(0);

    let report = serde_json::json!({
        "input": input,
        "width": w,
        "height": h,
        "proxy_width": working.proxy.width,
        "proxy_height": working.proxy.height,
        "decode_ms": (decode_ms * 100.0).round() / 100.0,
        "proxy_build_ms": (proxy_ms * 100.0).round() / 100.0,
        "first_preview_ms": (first_render_ms * 100.0).round() / 100.0,
        "total_ready_ms": (total_ms * 100.0).round() / 100.0,
        "working_mb": ((working.memory_bytes() as f64 / 1_048_576.0) * 100.0).round() / 100.0,
        "rss_mb": ((rss_kib as f64 / 1024.0) * 100.0).round() / 100.0,
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&report).unwrap_or_default()
    );
    Ok(())
}

pub fn run_bench_pipeline(input: &str, lut_path: Option<&Path>) -> Result<(), String> {
    let decoded = load_or_demo(input, 3000, 2000)?;
    let SourcePixels::Rgba8(rgba) = decoded.pixels else {
        return Err("unsupported source format".to_string());
    };
    let working = WorkingImage::from_rgba8(decoded.metadata.width, decoded.metadata.height, rgba);

    let lut = match lut_path {
        Some(p) => load_cube_lut(p)?,
        None => Lut3D::builtin(BuiltinLut::KodakWarm),
    };

    let mut recipe = EditRecipe::default();
    recipe.light.exposure = 0.35;
    recipe.light.contrast = 18.0;
    recipe.light.highlights = -32.0;
    recipe.light.shadows = 24.0;
    recipe.curves.master = vec![
        CurvePoint::new(0.0, 0.03),
        CurvePoint::new(0.25, 0.21),
        CurvePoint::new(0.75, 0.80),
        CurvePoint::new(1.0, 0.98),
    ];
    recipe.color.temp = 12.0;
    recipe.color.vibrance = 18.0;
    recipe.hsl.bands[HslChannel::Blue.index()].hue = -14.0;
    recipe.hsl.bands[HslChannel::Orange.index()].saturation = 16.0;
    recipe.grading.shadows.hue = 212.0;
    recipe.grading.shadows.sat = 26.0;
    recipe.grading.highlights.hue = 38.0;
    recipe.grading.highlights.sat = 22.0;
    recipe.lut.intensity = 80.0;
    recipe.effects.vignette_amount = -24.0;
    recipe.effects.grain_amount = 18.0;

    // Warm up LUT tables.
    let _ = render_preview(&working, &recipe, Some(&lut), RenderFlags::default());

    let iters = 5;
    let t_proxy = Instant::now();
    for _ in 0..iters {
        let _ = render_preview(&working, &recipe, Some(&lut), RenderFlags::default());
    }
    let proxy_ms = (t_proxy.elapsed().as_secs_f64() * 1000.0) / iters as f64;

    let t_drag = Instant::now();
    for _ in 0..iters {
        let _ = render_preview(
            &working,
            &recipe,
            Some(&lut),
            RenderFlags {
                fast_drag: true,
                ..Default::default()
            },
        );
    }
    let fast_drag_ms = (t_drag.elapsed().as_secs_f64() * 1000.0) / iters as f64;

    let t_export = Instant::now();
    let exported = render_export(&working, &recipe, Some(&lut), None);
    let export_ms = t_export.elapsed().as_secs_f64() * 1000.0;

    let t_bake = Instant::now();
    let _baked = bake_cube_lut("Bench 33", 33, &recipe, Some(&lut));
    let bake_lut_ms = t_bake.elapsed().as_secs_f64() * 1000.0;

    let report = serde_json::json!({
        "source": format!("{}x{}", working.source_width, working.source_height),
        "proxy": format!("{}x{}", working.proxy.width, working.proxy.height),
        "proxy_full_m2_pipeline_ms": (proxy_ms * 100.0).round() / 100.0,
        "fast_drag_m2_pipeline_ms": (fast_drag_ms * 100.0).round() / 100.0,
        "full_res_export_ms": (export_ms * 100.0).round() / 100.0,
        "export_dims": format!("{}x{}", exported.width, exported.height),
        "bake_33_cube_lut_ms": (bake_lut_ms * 100.0).round() / 100.0,
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&report).unwrap_or_default()
    );
    Ok(())
}

pub fn run_screenshot(args: &ScreenshotArgs) -> Result<(), String> {
    let theme = args.theme.unwrap_or_else(detect_theme_mode);
    let mut state = DarkroomState::new(theme);

    if args.input.eq_ignore_ascii_case("demo") {
        state.open_demo(1600, 1066);
    } else {
        state.open_path(Path::new(&args.input))?;
    }

    state.active_tool = args.panel;
    match args.subtab.as_deref() {
        Some("curve") => state.light_subtab = LightSubTab::Curve,
        Some("grading") => {
            state.color_subtab = ColorSubTab::Grading;
            state.grading_view = GradingViewMode::ThreeWay;
        }
        _ => {}
    }

    if args.filmstrip {
        state.show_filmstrip = true;
        if state.filmstrip.is_empty() {
            state.populate_demo_filmstrip();
        }
    }

    if args.split_wipe {
        state.split_wipe = Some(0.50);
    }

    // Apply realistic editorial edits when requested so screenshots show live grading & histogram!
    match args.preset.as_deref() {
        Some("editorial-warm") => {
            if let Some(p) = find_builtin_preset("editorial") {
                state.apply_preset(&p);
            }
        }
        Some("editorial") | Some("warm") => {
            state.recipe.light.exposure = 0.35;
            state.recipe.light.contrast = 18.0;
            state.recipe.light.highlights = -38.0;
            state.recipe.light.shadows = 28.0;
            state.recipe.light.whites = 12.0;
            state.recipe.light.blacks = -10.0;
            state.recipe.color.temp = 16.0;
            state.recipe.color.tint = 4.0;
            state.recipe.color.vibrance = 22.0;
            state.recipe.hsl.bands[HslChannel::Orange.index()].saturation = 18.0;
            state.recipe.hsl.bands[HslChannel::Orange.index()].luminance = 10.0;
            state.recipe.hsl.bands[HslChannel::Blue.index()].hue = -18.0;
            state.recipe.hsl.bands[HslChannel::Blue.index()].luminance = -14.0;
            state.selected_hsl = HslChannel::Blue;
        }
        Some("cinematic") => {
            state.recipe.light.exposure = 0.15;
            state.recipe.light.contrast = 24.0;
            state.recipe.light.highlights = -25.0;
            state.recipe.light.shadows = 16.0;
            state.recipe.color.temp = -8.0;
            state.recipe.color.vibrance = 14.0;
            state.recipe.hsl.bands[HslChannel::Aqua.index()].hue = -12.0;
            state.recipe.hsl.bands[HslChannel::Aqua.index()].saturation = 24.0;
            state.selected_hsl = HslChannel::Aqua;
        }
        Some("curve-demo") => {
            state.recipe.light.exposure = 0.20;
            state.recipe.light.highlights = -28.0;
            state.recipe.light.shadows = 22.0;
            state.apply_curve_preset(CurvePreset::MediumContrast);
            state.recipe.curves.master[0].y = 0.04;
            state.recipe.curves.blue = vec![
                CurvePoint::new(0.0, 0.06),
                CurvePoint::new(0.5, 0.50),
                CurvePoint::new(1.0, 0.96),
            ];
            state.selected_curve_pt = Some(2);
        }
        Some("grading-demo") => {
            state.recipe.light.exposure = 0.18;
            state.recipe.light.contrast = 14.0;
            state.recipe.grading.shadows.hue = 212.0;
            state.recipe.grading.shadows.sat = 38.0;
            state.recipe.grading.shadows.lum = -6.0;
            state.recipe.grading.midtones.hue = 36.0;
            state.recipe.grading.midtones.sat = 20.0;
            state.recipe.grading.highlights.hue = 44.0;
            state.recipe.grading.highlights.sat = 34.0;
            state.recipe.grading.highlights.lum = 8.0;
            state.recipe.grading.blending = 58.0;
            state.recipe.grading.balance = 10.0;
        }
        Some("effects-demo") => {
            state.recipe.light.exposure = 0.22;
            state.recipe.light.contrast = 16.0;
            state.recipe.color.temp = 12.0;
            state.recipe.effects.vignette_amount = -38.0;
            state.recipe.effects.vignette_midpoint = 48.0;
            state.recipe.effects.vignette_feather = 62.0;
            state.recipe.effects.grain_amount = 28.0;
            state.recipe.effects.grain_size = 34.0;
            state.recipe.effects.grain_roughness = 54.0;
        }
        Some(name) => {
            if let Some(p) = find_builtin_preset(name) {
                state.apply_preset(&p);
            }
        }
        None => {}
    }

    if let Some(kind) = args.builtin_lut {
        state.apply_builtin_lut(kind);
        state.recipe.lut.intensity = 85.0;
    } else if let Some(ref lut_path) = args.lut_path {
        state.load_lut_file(lut_path)?;
    }

    // Clear toast so screenshots look calm and intentional unless needed.
    state.toast = None;
    state.rerender_preview(false);

    let mut renderer = UiRenderer::new();
    let rgba = renderer.render_offscreen_rgba8(args.width, args.height, args.scale, &mut state);

    encode_image(
        &args.output,
        args.width,
        args.height,
        &rgba,
        ExportOptions {
            format: ExportFormat::Png,
            quality: 100,
            max_long_edge: None,
        },
    )?;

    println!(
        "Rendered {}x{} ({:?}) -> {}",
        args.width,
        args.height,
        theme,
        args.output.display()
    );
    Ok(())
}

pub fn run_export(args: &ExportArgs) -> Result<(), String> {
    let decoded = load_or_demo(&args.input.to_string_lossy(), 3000, 2000)?;
    let SourcePixels::Rgba8(rgba) = decoded.pixels else {
        return Err("unsupported pixel buffer".to_string());
    };
    let working = WorkingImage::from_rgba8(decoded.metadata.width, decoded.metadata.height, rgba);

    let mut recipe = if let Some(ref recipe_path) = args.recipe {
        let text = fs::read_to_string(recipe_path)
            .map_err(|e| format!("cannot read recipe '{}': {e}", recipe_path.display()))?;
        recipe_from_json(&text)?
    } else {
        load_recipe_for_photo(&args.input).unwrap_or_default()
    };

    let active_lut = if let Some(ref lut_path) = args.lut {
        Some(load_cube_lut(lut_path)?)
    } else {
        resolve_recipe_lut(&recipe)
    };

    if let Some(intensity) = args.lut_intensity {
        recipe.lut.intensity = intensity.clamp(0.0, 200.0);
    }

    let frame = render_export(&working, &recipe, active_lut.as_ref(), args.max_long_edge);
    let format = args.format.unwrap_or_else(|| {
        let ext = args
            .output
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext == "png" {
            ExportFormat::Png
        } else {
            ExportFormat::Jpeg
        }
    });

    encode_image(
        &args.output,
        frame.width,
        frame.height,
        &frame.rgba,
        ExportOptions {
            format,
            quality: args.quality,
            max_long_edge: args.max_long_edge,
        },
    )?;

    println!(
        "Exported {}x{} ({:?}) -> {}",
        frame.width,
        frame.height,
        format,
        args.output.display()
    );
    Ok(())
}

pub fn run_batch_export(args: &BatchExportArgs) -> Result<(), String> {
    if !args.input_dir.is_dir() {
        return Err(format!(
            "batch export input '{}' is not a directory",
            args.input_dir.display()
        ));
    }
    fs::create_dir_all(&args.output_dir).map_err(|e| {
        format!(
            "cannot create output directory '{}': {e}",
            args.output_dir.display()
        )
    })?;

    let override_preset = match args.preset.as_deref() {
        Some(name) => Some(find_builtin_preset(name).ok_or_else(|| {
            let names: Vec<String> = kalab_core::preset::builtin_presets()
                .into_iter()
                .map(|p| p.id)
                .collect();
            format!("unknown preset '{name}' (built-ins: {})", names.join(", "))
        })?),
        None => None,
    };
    let override_lut = match args.lut.as_deref() {
        Some(p) => Some(load_cube_lut(p)?),
        None => None,
    };

    let mut entries: Vec<_> = fs::read_dir(&args.input_dir)
        .map_err(|e| format!("cannot read '{}': {e}", args.input_dir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file() && ImageFormat::from_path(p).is_some_and(ImageFormat::is_supported_m1)
        })
        .collect();
    entries.sort();

    if entries.is_empty() {
        return Err(format!(
            "no supported images found in '{}'",
            args.input_dir.display()
        ));
    }

    let ext = match args.format {
        ExportFormat::Jpeg => "jpg",
        ExportFormat::Png => "png",
    };
    let opts = ExportOptions {
        format: args.format,
        quality: args.quality,
        max_long_edge: args.max_long_edge,
    };

    let start = Instant::now();
    let mut exported_count = 0usize;
    let mut skipped_count = 0usize;

    for path in &entries {
        let rec = load_photo_record(path).unwrap_or_default();
        if args.picked_only && rec.flag <= 0 {
            skipped_count += 1;
            continue;
        }
        let recipe = if let Some(ref p) = override_preset {
            p.recipe.clone()
        } else {
            rec.recipe
        };
        let lut = override_lut.clone().or_else(|| resolve_recipe_lut(&recipe));

        let decoded = decode_image(path)?;
        let SourcePixels::Rgba8(rgba) = decoded.pixels else {
            continue;
        };
        let working =
            WorkingImage::from_rgba8(decoded.metadata.width, decoded.metadata.height, rgba);
        let frame = render_export(&working, &recipe, lut.as_ref(), args.max_long_edge);

        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("photo");
        let out_path = args.output_dir.join(format!("{stem}_kalab.{ext}"));
        encode_image(&out_path, frame.width, frame.height, &frame.rgba, opts)?;
        exported_count += 1;
    }

    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    println!(
        "Batch exported {exported_count} photo(s) (skipped {skipped_count}) in {elapsed_ms:.1} ms -> {}",
        args.output_dir.display()
    );
    Ok(())
}

fn resolve_recipe_lut(recipe: &EditRecipe) -> Option<Lut3D> {
    let p = recipe.lut.path.as_deref()?;
    if let Some(name) = p.strip_prefix("builtin:") {
        BuiltinLut::ALL
            .into_iter()
            .find(|k| k.label() == name)
            .map(Lut3D::builtin)
    } else {
        load_cube_lut(Path::new(p)).ok()
    }
}

/// Keeps unused imports clean when `ThemeMode` is referenced across targets.
#[allow(dead_code)]
fn _theme_marker(_: ThemeMode) {}
