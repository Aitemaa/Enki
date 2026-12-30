use enki_core::curve::CurveChannel;
use enki_core::local::{HealSpot, Mask, MaskShape, PointColor};
use enki_core::lut::BuiltinLut;
use enki_core::recipe::{ColorWheel, CropRect, HslChannel};

use super::*;

fn photo(w: u32, h: u32) -> Vec<u8> {
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let wave = ((u * 23.0).sin() * (v * 17.0).cos() * 0.5 + 0.5) * 0.3;
            let edge = if (u * 6.0).fract() < 0.5 { 0.12 } else { 0.0 };
            let c = [
                0.15 + 0.6 * u + edge,
                0.2 + 0.5 * v + wave,
                0.7 - 0.4 * u + wave,
            ];
            rgb.extend(c.map(|c| (c.clamp(0.0, 1.0) * 255.0) as u8));
        }
    }
    rgb
}

fn image(w: u32, h: u32) -> WorkingImage {
    WorkingImage::from_rgb8(w, h, photo(w, h))
}

fn flat(w: u32, h: u32, v: u8) -> WorkingImage {
    WorkingImage::from_rgb8(w, h, vec![v; (w * h * 3) as usize])
}

fn export8(img: &mut WorkingImage, r: &EditRecipe) -> (u32, u32, Vec<u8>) {
    let f = render_export(img, r, None, ExportSettings::default());
    match f.pixels {
        ExportPixels::Rgb8(d) => (f.width, f.height, d),
        ExportPixels::Rgb16(_) => unreachable!(),
    }
}

fn preview(img: &mut WorkingImage, r: &EditRecipe) -> RenderedFrame {
    render_preview(
        img,
        r,
        None,
        RenderFlags::default(),
        &mut RenderCache::default(),
    )
}

fn edited() -> EditRecipe {
    let mut r = EditRecipe::default();
    r.light.exposure = 0.4;
    r.light.contrast = 18.0;
    r.light.highlights = -45.0;
    r.light.shadows = 38.0;
    r.light.blacks = -12.0;
    r.color.temp = 14.0;
    r.color.vibrance = 25.0;
    r.hsl.bands[HslChannel::Blue.index()].hue = -30.0;
    r.grading.shadows = ColorWheel::new(210.0, 25.0, 4.0);
    r.effects.clarity = 30.0;
    r.effects.dehaze = 20.0;
    r.effects.vignette_amount = -25.0;
    r
}

fn psnr(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let mse = a
        .iter()
        .zip(b)
        .map(|(&a, &b)| (a as f64 - b as f64).powi(2))
        .sum::<f64>()
        / a.len() as f64;
    10.0 * (255.0_f64.powi(2) / mse.max(1e-9)).log10()
}

fn drop_alpha(rgba: &[u8]) -> Vec<u8> {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect()
}

#[test]
fn identity_recipe_is_byte_exact_for_8_and_16_bit() {
    assert_eq!(
        eval_pixel_srgb8([24, 128, 231], &EditRecipe::default()),
        [24, 128, 231]
    );
    let mut img = image(301, 203);
    let (_, _, out) = export8(&mut img, &EditRecipe::default());
    assert_eq!(out, photo(301, 203));
    assert_eq!(
        drop_alpha(&preview(&mut img, &EditRecipe::default()).rgba),
        out
    );

    let data: Vec<u16> = (0..64 * 64 * 3).map(|i| (i * 5 % 65_536) as u16).collect();
    let mut img = WorkingImage::new(SourceImage {
        width: 64,
        height: 64,
        data: SourceData::Rgb16(data.clone()),
        space: SourceSpace::Srgb,
    });
    let settings = ExportSettings {
        sixteen_bit: true,
        ..Default::default()
    };
    let f = render_export(&mut img, &EditRecipe::default(), None, settings);
    let ExportPixels::Rgb16(out) = f.pixels else {
        panic!("expected 16-bit output");
    };
    for (a, b) in out.iter().zip(&data) {
        assert!(a.abs_diff(*b) <= 1, "{a} vs {b}");
    }
}

#[test]
fn plus_one_ev_doubles_linear_luminance() {
    let mut r = EditRecipe::default();
    r.light.exposure = 1.0;
    for c in eval_global_tone_color_linear([0.18; 3], &r) {
        assert!((c - 0.36).abs() < 1e-6, "expected 0.36, got {c}");
    }
}

#[test]
fn positive_exposure_rolls_highlights_off_instead_of_clipping() {
    let mut r = EditRecipe::default();
    r.light.exposure = 1.0;
    let at = |v: f32| eval_global_tone_color_linear([v; 3], &r)[0];
    assert!(at(0.6) < 1.0 && at(0.75) < 1.0);
    assert!(at(0.75) > at(0.6) && at(0.6) > at(0.45));
}

#[test]
fn minus_hundred_saturation_produces_neutral_gray() {
    let mut r = EditRecipe::default();
    r.color.saturation = -100.0;
    let out = eval_global_tone_color_linear([0.8, 0.2, 0.1], &r);
    assert!((out[0] - out[1]).abs() < 1e-4 && (out[1] - out[2]).abs() < 1e-4);
}

#[test]
fn hsl_hue_shift_moves_blue_without_shifting_neutral_gray() {
    let mut r = EditRecipe::default();
    r.hsl.bands[HslChannel::Blue.index()].hue = 80.0;
    let gray = eval_global_tone_color_linear([0.25; 3], &r);
    assert!((gray[0] - gray[1]).abs() < 1e-4 && (gray[1] - gray[2]).abs() < 1e-4);
    let blue = [0.05, 0.15, 0.85];
    let out = eval_global_tone_color_linear(blue, &r);
    assert!((out[0] - blue[0]).abs() > 0.02 || (out[1] - blue[1]).abs() > 0.02);
}

#[test]
fn lut_and_hsl_stack_and_bake_cleanly() {
    let mut r = EditRecipe::default();
    r.light.exposure = 0.25;
    r.hsl.bands[HslChannel::Orange.index()].saturation = 20.0;
    r.lut.intensity = 75.0;
    let lut = Lut3D::builtin(BuiltinLut::KodakWarm);
    let baked = bake_cube_lut("Test Baked", 17, &r, Some(&lut));
    let parsed = Lut3D::parse_cube(&baked.to_cube_string()).expect("valid baked cube");
    assert_eq!(parsed.size, 17);
    let direct = Tone::new(&r, &[], Some(&lut), [1.0; 3]).eval_one([0.2; 3]);
    let s = linear_to_srgb(0.2);
    let via = baked.sample_tetrahedral([s; 3]);
    for c in 0..3 {
        assert!((linear_to_srgb(direct[c]) - via[c]).abs() < 0.01);
    }
}

#[test]
fn tone_curve_adjusts_shadows_and_per_channel_red() {
    let mut r = EditRecipe::default();
    r.curves.insert_point(CurveChannel::Master, 0.25, 0.14);
    r.curves.insert_point(CurveChannel::Red, 0.5, 0.68);
    let dark = eval_pixel_srgb8([64; 3], &r);
    assert!(dark[1] < 50, "expected shadow darken, got {dark:?}");
    let mid = eval_pixel_srgb8([128; 3], &r);
    assert!(mid[0] > mid[1] + 20, "expected red boost, got {mid:?}");
}

#[test]
fn three_way_grading_tints_shadows_cool_and_highlights_warm() {
    let mut r = EditRecipe::default();
    r.grading.shadows = ColorWheel::new(205.0, 50.0, 0.0);
    r.grading.highlights = ColorWheel::new(40.0, 50.0, 0.0);
    let shadow = eval_pixel_srgb8([48; 3], &r);
    assert!(
        shadow[2] > shadow[0] + 5,
        "expected cool shadow, got {shadow:?}"
    );
    let hi = eval_pixel_srgb8([215; 3], &r);
    assert!(hi[0] > hi[2] + 5, "expected warm highlight, got {hi:?}");
}

#[test]
fn extreme_recipes_never_produce_non_finite_values() {
    for sign in [-1.0_f32, 1.0] {
        let mut r = EditRecipe::default();
        r.light.exposure = 5.0 * sign;
        for v in [
            &mut r.light.contrast,
            &mut r.light.highlights,
            &mut r.light.shadows,
            &mut r.light.whites,
            &mut r.light.blacks,
            &mut r.color.temp,
            &mut r.color.tint,
            &mut r.color.vibrance,
            &mut r.color.saturation,
        ] {
            *v = 100.0 * sign;
        }
        for b in &mut r.hsl.bands {
            b.hue = 100.0 * sign;
            b.saturation = 100.0 * sign;
            b.luminance = 100.0 * sign;
        }
        for px in [
            [0.0; 3],
            [1.0; 3],
            [1.0, 0.0, 0.0],
            [-0.1, 0.4, 0.9],
            [8.0; 3],
        ] {
            let out = eval_global_tone_color_linear(px, &r);
            assert!(out.iter().all(|v| v.is_finite()), "{px:?} -> {out:?}");
        }
    }
}

#[test]
fn rotation_and_flips_move_pixels_exactly() {
    let (w, h) = (31_usize, 17_usize);
    let src = photo(w as u32, h as u32);
    let mut img = image(w as u32, h as u32);
    let px = |d: &[u8], w: usize, x: usize, y: usize| d[(y * w + x) * 3..][..3].to_vec();

    let mut r = EditRecipe::default();
    r.geometry.rotate_90 = 1;
    let (ow, oh, out) = export8(&mut img, &r);
    assert_eq!((ow, oh), (17, 31));
    for (x, y) in [(0, 0), (16, 0), (5, 20), (16, 30)] {
        assert_eq!(px(&out, 17, x, y), px(&src, w, y, h - 1 - x));
    }
    r.geometry.rotate_90 = 0;
    r.geometry.flip_h = true;
    let (_, _, out) = export8(&mut img, &r);
    assert_eq!(px(&out, w, 3, 9), px(&src, w, w - 1 - 3, 9));

    r.geometry.flip_h = false;
    r.geometry.crop = CropRect {
        x: 0.2,
        y: 0.3,
        w: 0.5,
        h: 0.5,
    };
    let (ow, _, out) = export8(&mut img, &r);
    let (cx, cy) = (
        (0.2_f32 * 31.0).round() as usize,
        (0.3_f32 * 17.0).round() as usize,
    );
    assert_eq!(px(&out, ow as usize, 4, 2), px(&src, w, cx + 4, cy + 2));
}

#[test]
fn rotated_crop_dimensions_match() {
    let mut img = flat(200, 100, 128);
    let mut r = EditRecipe::default();
    r.geometry.rotate_90 = 1;
    r.geometry.crop = CropRect {
        x: 0.1,
        y: 0.1,
        w: 0.5,
        h: 0.5,
    };
    let (w, h, _) = export8(&mut img, &r);
    assert_eq!((w, h), (50, 100));
}

#[test]
fn preview_matches_downscaled_export_above_45_db() {
    let mut img = image(3000, 2000);
    let r = edited();
    let p = preview(&mut img, &r);
    let settings = ExportSettings {
        max_long_edge: Some(2048),
        ..Default::default()
    };
    let e = render_export(&mut img, &r, None, settings);
    assert_eq!((e.width, e.height), (p.width, p.height));
    let ExportPixels::Rgb8(e) = e.pixels else {
        unreachable!()
    };
    let db = psnr(&drop_alpha(&p.rgba), &e);
    assert!(db > 45.0, "PSNR {db:.1} dB");
}

#[test]
fn zoomed_region_matches_the_same_part_of_the_export() {
    let mut img = image(3000, 2000);
    let mut r = edited();
    r.geometry.straighten_deg = 3.0;
    let (w, h, full) = export8(&mut img, &r);
    let view = RegionView {
        full: [w, h],
        rect: [700, 500, 400, 300],
    };
    let f = render_region(
        &mut img,
        &r,
        None,
        RenderFlags::default(),
        view,
        &RenderCache::default(),
    );
    let mut cut = Vec::new();
    for y in 500..800 {
        cut.extend_from_slice(&full[(y * w as usize + 700) * 3..][..400 * 3]);
    }
    let db = psnr(&drop_alpha(&f.rgba), &cut);
    assert!(db > 48.0, "PSNR {db:.1} dB");
}

#[test]
fn cached_previews_equal_fresh_ones_through_an_edit_session() {
    let mut img = image(1500, 1000);
    let mut cache = RenderCache::default();
    let mut r = EditRecipe::default();
    let steps: [&dyn Fn(&mut EditRecipe); 9] = [
        &|r| r.light.exposure = 0.5,
        &|r| r.effects.clarity = 40.0,
        &|r| r.light.shadows = 30.0,
        &|r| r.effects.clarity = 0.0,
        &|r| r.geometry.straighten_deg = 4.0,
        &|r| r.detail.sharpen_amount = 80.0,
        &|r| {
            let mut m = Mask::new(
                "m".into(),
                MaskShape::Linear {
                    from: [0.5, 0.1],
                    to: [0.5, 0.5],
                },
            );
            m.sliders.exposure = -1.0;
            r.masks.push(m);
        },
        &|r| {
            r.heals.push(HealSpot {
                clone_mode: false,
                points: vec![[0.4, 0.3]],
                offset: [0.1, 0.0],
                radius: 0.03,
                feather: 30.0,
                opacity: 100.0,
            })
        },
        &|r| r.heals.clear(),
    ];
    for (i, step) in steps.iter().enumerate() {
        step(&mut r);
        for fast_drag in [true, false] {
            let flags = RenderFlags {
                fast_drag,
                ..Default::default()
            };
            let cached = render_preview(&mut img, &r, None, flags, &mut cache);
            let fresh = render_preview(&mut img, &r, None, flags, &mut RenderCache::default());
            assert!(cached.rgba == fresh.rgba, "step {i} fast={fast_drag}");
        }
    }
}

#[test]
fn full_coverage_mask_equals_the_global_slider() {
    let mut img = image(400, 300);
    let mut global = EditRecipe::default();
    global.light.exposure = -0.8;
    global.color.saturation = 30.0;
    let mut local = EditRecipe::default();
    let mut m = Mask::new(
        "all".into(),
        MaskShape::LumaRange {
            lo: 0.0,
            hi: 100.0,
            falloff: 100.0,
        },
    );
    m.sliders.exposure = -0.8;
    m.sliders.saturation = 30.0;
    local.masks.push(m);
    let (_, _, a) = export8(&mut img, &global);
    let (_, _, b) = export8(&mut img, &local);
    assert!(psnr(&a, &b) > 55.0);
}

#[test]
fn masked_edit_leaves_the_rest_of_the_photo_alone() {
    let mut img = image(400, 300);
    let mut r = EditRecipe::default();
    let mut m = Mask::new(
        "spot".into(),
        MaskShape::Radial {
            center: [0.25, 0.35],
            radius: [0.1, 0.1],
            angle_deg: 0.0,
            feather: 50.0,
        },
    );
    m.sliders.exposure = 1.5;
    m.sliders.clarity = 50.0;
    r.masks.push(m);
    let before = preview(&mut img, &EditRecipe::default()).rgba;
    let after = preview(&mut img, &r).rgba;
    let at = |d: &[u8], x: usize, y: usize| d[(y * 400 + x) * 4 + 1];
    assert!(at(&after, 100, 140) > at(&before, 100, 140) + 20);
    assert_eq!(at(&after, 300, 200), at(&before, 300, 200));
}

fn stddev(d: &[u8], idx: impl Iterator<Item = usize>) -> f64 {
    let v: Vec<f64> = idx.map(|i| d[i] as f64).collect();
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    (v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / v.len() as f64).sqrt()
}

fn textured(amp: f32, freq: f32) -> WorkingImage {
    let (w, h) = (600_u32, 400_u32);
    let mut rgb = Vec::new();
    for i in 0..w * h {
        let (x, y) = (i % w, i / w);
        let n = amp * ((x as f32 * freq).sin() * (y as f32 * freq * 0.9).cos());
        let v = (120.0 + n).clamp(0.0, 255.0) as u8;
        rgb.extend([v; 3]);
    }
    WorkingImage::from_rgb8(w, h, rgb)
}

#[test]
fn clarity_and_texture_change_local_contrast_in_both_directions() {
    let area = || (0..600 * 400 * 4).step_by(4);
    for (pick, freq) in [(0, 0.35), (1, 1.1)] {
        let mut img = textured(16.0, freq);
        let base = stddev(&preview(&mut img, &EditRecipe::default()).rgba, area());
        let mut sd = |v: f32| {
            let mut r = EditRecipe::default();
            if pick == 0 {
                r.effects.clarity = v;
            } else {
                r.effects.texture = v;
            }
            stddev(&preview(&mut img, &r).rgba, area())
        };
        let (up, down) = (sd(80.0), sd(-80.0));
        assert!(up > base * 1.15, "slider {pick}: {up} vs {base}");
        assert!(down < base * 0.88, "slider {pick}: {down} vs {base}");
    }
}

#[test]
fn dehaze_restores_contrast_and_negative_adds_haze() {
    let (w, h) = (600_u32, 400_u32);
    let mut rgb = Vec::new();
    for i in 0..w * h {
        let (x, y) = (i % w, i / w);
        let t = 0.35 + 0.65 * y as f32 / h as f32;
        let scene = if (x / 40 + y / 40) % 2 == 0 {
            0.05
        } else {
            0.5
        };
        let lin = scene * t + 0.8 * (1.0 - t);
        rgb.extend([(linear_to_srgb(lin) * 255.0) as u8; 3]);
    }
    let mut img = WorkingImage::from_rgb8(w, h, rgb);
    let mut sd = |v: f32| {
        let mut r = EditRecipe::default();
        r.effects.dehaze = v;
        let f = preview(&mut img, &r);
        stddev(&f.rgba, (0..600 * 60).map(|i| i * 4))
    };
    let base = sd(0.0);
    assert!(sd(70.0) > base * 1.3);
    assert!(sd(-70.0) < base * 0.9);
}

#[test]
fn sharpening_steepens_edges_and_masking_protects_flat_areas() {
    let (w, h) = (300_u32, 100_u32);
    let mut rgb = Vec::new();
    for i in 0..w * h {
        let x = i % w;
        let noise = (i * 7919 % 7) as i32 - 3;
        let ramp = ((x as i32 - 148) * 25).clamp(0, 100);
        rgb.extend([(80 + ramp + noise) as u8; 3]);
    }
    let mut img = WorkingImage::from_rgb8(w, h, rgb);
    let mut run = |amount: f32, masking: f32| {
        let mut r = EditRecipe::default();
        r.detail.sharpen_amount = amount;
        r.detail.sharpen_masking = masking;
        r.detail.sharpen_detail = 80.0;
        let (_, _, d) = export8(&mut img, &r);
        let row = 50 * 300;
        let span = (row + 143..row + 158).map(|i| d[i * 3]);
        let swing = span.clone().max().unwrap() - span.min().unwrap();
        let flat = stddev(&d, (0..100 * 100).map(|i| (i / 100 * 300 + i % 100) * 3));
        (swing, flat)
    };
    let (s0, f0) = run(0.0, 0.0);
    let (s1, f1) = run(100.0, 0.0);
    let (s2, f2) = run(100.0, 80.0);
    assert!(s1 > s0 + 8, "{s1} vs {s0}");
    assert!(f1 > f0 * 1.3, "{f1} vs {f0}");
    assert!(s2 > s0 + 8 && f2 < f0 * 1.15, "{s2} {f2}");
}

#[test]
fn noise_reduction_flattens_noise_and_keeps_edges() {
    let (w, h) = (300_u32, 200_u32);
    let mut rgb = Vec::new();
    for i in 0..w * h {
        let base = if i % w < 150 { 70 } else { 170 };
        for c in 0..3 {
            let n = ((i * 31 + c * 17).wrapping_mul(2_654_435_761) >> 24) as i32 % 25 - 12;
            rgb.push((base + n) as u8);
        }
    }
    let mut img = WorkingImage::from_rgb8(w, h, rgb);
    let mut r = EditRecipe::default();
    let area = || (0..100 * 100).map(|i| ((i / 100 + 50) * 300 + 20 + i % 100) * 3);
    let (_, _, before) = export8(&mut img, &r);
    r.detail.nr_luma = 60.0;
    r.detail.nr_color = 60.0;
    let (_, _, after) = export8(&mut img, &r);
    assert!(stddev(&after, area()) < stddev(&before, area()) * 0.5);
    let at = |x: usize| after[(100 * 300 + x) * 3] as i32;
    assert!(at(155) - at(144) > 75, "edge kept: {}", at(155) - at(144));
}

#[test]
fn point_color_shifts_only_the_sampled_color() {
    let mut r = EditRecipe::default();
    let red = [0.5, 0.05, 0.04];
    let mut p = PointColor::new(enki_core::color::linear_srgb_to_oklab(red));
    p.hue = 70.0;
    r.point_colors.push(p);
    let moved = eval_global_tone_color_linear(red, &r);
    assert!(moved[1] > red[1] + 0.03, "{moved:?}");
    let blue = [0.05, 0.1, 0.6];
    let kept = eval_global_tone_color_linear(blue, &r);
    for c in 0..3 {
        assert!((kept[c] - blue[c]).abs() < 1e-3, "{kept:?}");
    }
}

#[test]
fn post_crop_vignette_darkens_corners_while_preserving_center() {
    let mut img = flat(120, 80, 160);
    let mut r = EditRecipe::default();
    r.effects.vignette_amount = -60.0;
    let (_, _, d) = export8(&mut img, &r);
    assert!(d[(40 * 120 + 60) * 3] >= 156);
    assert!(d[0] < 110);
}

#[test]
fn film_grain_is_deterministic_and_adds_midtone_texture() {
    let mut img = flat(96, 64, 128);
    let mut r = EditRecipe::default();
    r.effects.grain_amount = 45.0;
    r.effects.grain_size = 30.0;
    let (_, _, a) = export8(&mut img, &r);
    let (_, _, b) = export8(&mut img, &r);
    assert_eq!(a, b, "grain must be deterministic");
    let (lo, hi) = (a.iter().min().unwrap(), a.iter().max().unwrap());
    assert!(hi - lo > 12, "min={lo}, max={hi}");
}

#[test]
fn lens_vignette_and_chromatic_aberration_correct_known_defects() {
    let (w, h) = (900_u32, 600_u32);
    let (cx, cy) = (450.0_f32, 300.0_f32);
    let shift = 40.0 / 100.0 * 0.003 * 4.0;
    let scene = |x: f32, y: f32| {
        let (dx, dy) = (x - cx, y - cy);
        if (dx.hypot(dy) / 14.0).fract() < 0.5 {
            0.7
        } else {
            0.2
        }
    };
    let mut rgb = Vec::new();
    for i in 0..w * h {
        let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        let k = 1.0 / (1.0 + shift / 2.0);
        let r = scene(cx + (x - cx) * k, cy + (y - cy) * k);
        let g = scene(x, y);
        rgb.extend([r, g, g].map(|v| (linear_to_srgb(v) * 255.0) as u8));
    }
    let img = WorkingImage::from_rgb8(w, h, rgb);
    let (red, blue) = estimate_ca(&img.source);
    assert!(red > 30.0, "red {red}");
    assert_eq!(blue, 0.0);

    let mut lit = flat(300, 200, 120);
    let mut r = EditRecipe::default();
    r.optics.vignette = 50.0;
    let (_, _, d) = export8(&mut lit, &r);
    assert!(d[0] > 140 && d[(100 * 300 + 150) * 3].abs_diff(120) <= 1);
}

#[test]
fn wide_gamut_export_keeps_p3_colors_that_srgb_clips() {
    let mut img = WorkingImage::new(SourceImage {
        width: 8,
        height: 8,
        data: SourceData::Rgb16([65_535_u16, 0, 0].repeat(64)),
        space: SourceSpace::DisplayP3,
    });
    let mut run = |gamut| {
        let s = ExportSettings {
            gamut,
            sixteen_bit: true,
            ..Default::default()
        };
        match render_export(&mut img, &EditRecipe::default(), None, s).pixels {
            ExportPixels::Rgb16(d) => [d[0], d[1], d[2]],
            ExportPixels::Rgb8(_) => unreachable!(),
        }
    };
    let p3 = run(OutputGamut::DisplayP3);
    assert!(p3[0] > 65_400 && p3[1] < 400 && p3[2] < 400, "{p3:?}");
    assert_eq!(run(OutputGamut::Srgb), [65_535, 0, 0]);
}

#[test]
fn resized_export_averages_fine_detail_instead_of_aliasing() {
    let (w, h) = (1200_u32, 800_u32);
    let rgb = (0..w * h)
        .flat_map(|i| [if (i % w + i / w) % 2 == 0 { 255 } else { 0 }; 3])
        .collect();
    let mut img = WorkingImage::from_rgb8(w, h, rgb);
    let s = ExportSettings {
        max_long_edge: Some(500),
        ..Default::default()
    };
    let ExportPixels::Rgb8(d) = render_export(&mut img, &EditRecipe::default(), None, s).pixels
    else {
        unreachable!()
    };
    let want = (linear_to_srgb(0.5) * 255.0) as u8;
    assert!(d.iter().all(|v| v.abs_diff(want) < 22));
}

/// Run with `cargo test --release -p enki-engine -- --ignored --nocapture`.
#[test]
#[ignore = "timing probe"]
fn stage_timings() {
    let mut img = image(6000, 4000);
    let mut c = Chunk::new(0);
    let film = Lut3D::builtin(BuiltinLut::KodakWarm);
    for (name, r, lut) in [
        (
            "exposure",
            {
                let mut r = EditRecipe::default();
                r.light.exposure = 0.3;
                r
            },
            None,
        ),
        ("full", edited(), None),
        ("full + LUT", edited(), Some(&film)),
    ] {
        let tone = Tone::new(&r, &[], lut, [1.0; 3]);
        let fin = effects::Finish::new(&r.effects, 100, 100, OutputGamut::Srgb);
        let mut best = [f64::MAX; 2];
        for _ in 0..200 {
            let t = std::time::Instant::now();
            for _ in 0..100 {
                c.r = std::hint::black_box([0.3; N]);
                c.g = std::hint::black_box([0.2; N]);
                c.b = std::hint::black_box([0.1; N]);
                tone.eval(&mut c);
            }
            best[0] = best[0].min(t.elapsed().as_nanos() as f64 / 6400.0);
            let t = std::time::Instant::now();
            for _ in 0..100 {
                fin.apply([&mut c.r, &mut c.g, &mut c.b], &[0.1; N], 0.2);
            }
            best[1] = best[1].min(t.elapsed().as_nanos() as f64 / 6400.0);
        }
        println!(
            "{name}: tone {:.2} ns/px, finish {:.2} ns/px",
            best[0], best[1]
        );
    }
    let time = |label: &str, f: &mut dyn FnMut()| {
        f();
        let t = std::time::Instant::now();
        for _ in 0..4 {
            f();
        }
        println!("{label:<34}{:>7.2} ms", t.elapsed().as_secs_f64() * 250.0);
    };
    let mut cache = RenderCache::default();
    let mut simple = EditRecipe::default();
    simple.light.exposure = 0.3;
    for (name, r, lut) in [
        ("exposure", simple.clone(), None),
        ("full edit", edited(), None),
        ("full edit + LUT", edited(), Some(&film)),
    ] {
        for fast_drag in [true, false] {
            let flags = RenderFlags {
                fast_drag,
                ..Default::default()
            };
            time(&format!("{name} drag fast={fast_drag}"), &mut || {
                render_preview(&mut img, &r, lut, flags, &mut cache);
            });
        }
    }
    let mut detail = edited();
    detail.detail.nr_luma = 40.0;
    detail.detail.sharpen_amount = 60.0;
    let mut k = 0.0;
    time("base rebuild (straighten + NR)", &mut || {
        k += 0.1;
        detail.geometry.straighten_deg = k;
        render_preview(&mut img, &detail, None, RenderFlags::default(), &mut cache);
    });
    let view = RegionView {
        full: [6000, 4000],
        rect: [1500, 1000, 1600, 1000],
    };
    time("100% region, full edit", &mut || {
        render_region(
            &mut img,
            &edited(),
            None,
            RenderFlags::default(),
            view,
            &cache,
        );
    });
    time("24 MP export, full edit", &mut || {
        render_export(&mut img, &edited(), None, ExportSettings::default());
    });
    time("24 MP export, NR + sharpen", &mut || {
        render_export(&mut img, &detail, None, ExportSettings::default());
    });
}

#[test]
fn auto_tone_lifts_dark_photos_and_auto_wb_removes_a_cast() {
    let (w, h) = (240, 160);
    let make = |f: &dyn Fn(f32) -> [f32; 3]| {
        let rgb = (0..w * h)
            .flat_map(|i| {
                let t = (i % w) as f32 / w as f32 * 0.8 + (i / w) as f32 / h as f32 * 0.2;
                f(t).map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8)
            })
            .collect();
        WorkingImage::from_rgb8(w as u32, h as u32, rgb)
    };
    let dark = auto_tone(&make(&|t| [t * 0.35; 3]));
    let bright = auto_tone(&make(&|t| [0.55 + t * 0.45; 3]));
    assert!(dark.exposure > 0.4 && dark.whites > 0.0, "{dark:?}");
    assert!(bright.exposure < -0.2 && bright.blacks < 0.0, "{bright:?}");

    let cast = make(&|t| [0.1 + t * 0.8, 0.1 + t * 0.72, 0.1 + t * 0.6]);
    let (temp, tint) = auto_white_balance(&cast);
    assert!(temp < -10.0, "warm cast should cool: {temp}");
    let gains = enki_core::color::white_balance_gains(temp, tint);
    let mid = sample_linear(&cast, [0.5, 0.33]);
    let (r, b) = (mid[0] * gains[0], mid[2] * gains[2]);
    assert!((r / b - 1.0).abs() < 0.25, "{r} vs {b}");
}
