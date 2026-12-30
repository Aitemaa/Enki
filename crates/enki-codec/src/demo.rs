//! Built-in demo photo.

use rayon::prelude::*;

use crate::{DecodedImage, ImageFormat, ImageMetadata, SourcePixels};

/// Generates a rich photographic golden-hour alpine lake scene for `--screenshot` and `--bench-startup`.
///
/// Includes deep blue zenith sky, warm amber sunset glow, crimson/magenta clouds, emerald pines,
/// sunlit stone ridges, and shimmering aqua lake reflections so Light, WB, HSL, and LUT controls
/// visibly respond across every color band.
pub fn generate_demo_image(width: u32, height: u32) -> DecodedImage {
    let w = width.max(64);
    let h = height.max(64);
    let (wf, hf) = (w as f32, h as f32);
    let horizon = 0.57_f32;
    let sun_x = 0.64_f32;
    let sun_y = 0.44_f32;

    let mut rgb = vec![0u8; w as usize * h as usize * 3];
    rgb.par_chunks_mut(w as usize * 3)
        .enumerate()
        .for_each(|(y, row)| {
            let ny = y as f32 / hf;
            for (x, px) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                *px = eval_demo_scene(x as f32 / wf, ny, horizon, sun_x, sun_y)
                    .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
        });

    DecodedImage {
        format: ImageFormat::Png,
        metadata: ImageMetadata {
            width: w,
            height: h,
            camera_model: Some("Enki Reference".to_string()),
            lens_model: Some("35mm f/1.8".to_string()),
            focal_length: Some("35mm".to_string()),
            aperture: Some("f/2.8".to_string()),
            shutter_speed: Some("1/500s".to_string()),
            iso: Some(100),
            orientation: 1,
            incomplete: false,
            exif: Vec::new(),
        },
        pixels: SourcePixels::Rgb8(rgb),
        wide_gamut: false,
    }
}

fn eval_demo_scene(nx: f32, ny: f32, horizon: f32, sun_x: f32, sun_y: f32) -> [f32; 3] {
    // Multi-frequency ridge silhouettes.
    let far_ridge = horizon
        - 0.14 * (nx * 4.2 + 0.6).sin().abs()
        - 0.06 * (nx * 9.5 + 1.4).sin()
        - 0.025 * (nx * 23.0).cos();
    let mid_ridge =
        horizon - 0.08 * ((nx - 0.12) * 5.8).cos().abs() - 0.03 * (nx * 14.0 + 0.3).sin() + 0.02;
    let pine_line = horizon
        - 0.015
        - 0.035 * ((nx - 0.25) * 3.1).cos().max(0.0)
        - 0.018 * (nx * 68.0).sin().abs() * (1.0 - (nx - 0.18).abs().min(0.6));

    // Sky + sunset glow helper.
    let sky_color = |sx: f32, sy: f32| -> [f32; 3] {
        let t = (sy / horizon).clamp(0.0, 1.0);
        let zenith = [0.09_f32, 0.22, 0.46];
        let mid_sky = [0.22_f32, 0.45, 0.68];
        let horiz = [0.95_f32, 0.56, 0.30];
        let base = if t < 0.55 {
            lerp3(zenith, mid_sky, t / 0.55)
        } else {
            lerp3(mid_sky, horiz, (t - 0.55) / 0.45)
        };

        let dx = (sx - sun_x) * 1.45;
        let dy = sy - sun_y;
        let dist = (dx * dx + dy * dy).sqrt();
        let halo = (-dist * 3.2).exp();
        let core = (-dist * 18.0).exp();

        // Layered sunset cloud wisps (warm rose/magenta + gold).
        let cloud_n =
            ((sx * 7.5 + sy * 3.0).sin() * 0.5 + 0.5) * ((sx * 16.0 - sy * 9.0).cos() * 0.5 + 0.5);
        let cloud_band = (1.0 - ((sy - 0.27).abs() / 0.18)).clamp(0.0, 1.0) * cloud_n;
        let cloud_col = lerp3([0.84, 0.36, 0.52], [0.99, 0.72, 0.38], halo);

        let mut c = lerp3(base, cloud_col, cloud_band * 0.55);
        c[0] += halo * 0.42 + core * 0.55;
        c[1] += halo * 0.24 + core * 0.48;
        c[2] += halo * 0.07 + core * 0.28;
        c
    };

    if ny < horizon {
        // Above water: sky, far mountains, mid mountains, emerald pine foreground.
        if ny < far_ridge {
            sky_color(nx, ny)
        } else if ny < mid_ridge {
            let depth = ((ny - far_ridge) / 0.16).clamp(0.0, 1.0);
            let rock_tex = 0.04 * (nx * 41.0 + ny * 29.0).sin();
            let sun_rim = (1.0 - (nx - sun_x).abs() * 2.1).clamp(0.0, 1.0) * (1.0 - depth);
            let col = lerp3([0.24, 0.28, 0.42], [0.14, 0.18, 0.28], depth);
            [
                col[0] + rock_tex + sun_rim * 0.26,
                col[1] + rock_tex + sun_rim * 0.14,
                col[2] + rock_tex + sun_rim * 0.05,
            ]
        } else if ny < pine_line {
            let depth = ((ny - mid_ridge) / 0.12).clamp(0.0, 1.0);
            let facet = 0.05 * (nx * 55.0 - ny * 40.0).cos();
            let base = lerp3([0.32, 0.25, 0.22], [0.16, 0.15, 0.16], depth);
            [
                base[0] + facet,
                base[1] + facet * 0.8,
                base[2] + facet * 0.7,
            ]
        } else {
            // Emerald & autumn-gold lakeside trees.
            let grain = 0.03 * (nx * 90.0 + ny * 110.0).sin();
            let warm_foliage = ((nx * 19.0).sin() * 0.5 + 0.5).powf(2.0);
            let pine = [0.09, 0.24, 0.14];
            let autumn = [0.48, 0.28, 0.10];
            let c = lerp3(pine, autumn, warm_foliage * 0.35);
            [c[0] + grain, c[1] + grain, c[2] + grain]
        }
    } else {
        // Lake reflection with subtle horizontal water ripples and aqua tint.
        let water_t = ((ny - horizon) / (1.0 - horizon)).clamp(0.0, 1.0);
        let ripple = 0.008 * (ny * 150.0 + nx * 18.0).sin() * (0.3 + water_t);
        let ref_y = (horizon - (ny - horizon) * 0.85 + ripple).clamp(0.02, horizon - 0.002);
        let ref_x = (nx + ripple * 1.6).clamp(0.0, 1.0);
        let refl = sky_color(ref_x, ref_y);
        let aqua_water = lerp3([0.10, 0.30, 0.36], [0.05, 0.14, 0.20], water_t);
        let mut c = lerp3(refl, aqua_water, 0.34 + water_t * 0.30);

        // Sun shimmer column on water.
        let col_dx = (nx - sun_x).abs();
        let shimmer = (-(col_dx * (14.0 - water_t * 6.0)).powi(2)).exp()
            * ((ny * 220.0 + nx * 24.0).sin() * 0.5 + 0.5);
        c[0] += shimmer * 0.45;
        c[1] += shimmer * 0.28;
        c[2] += shimmer * 0.10;

        // Warm rocky shoreline pebble accent in bottom-left corner.
        let shore = 0.88 - 0.18 * (1.0 - nx * 1.4).max(0.0) + 0.015 * (nx * 35.0).sin();
        if ny > shore {
            let tex = 0.04 * (nx * 80.0 + ny * 70.0).cos();
            c = [0.22 + tex, 0.18 + tex, 0.15 + tex];
        }
        c
    }
}

#[inline]
fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}
