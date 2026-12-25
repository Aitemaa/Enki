//! Camera RAW: embedded preview extraction and scene-linear develop.

use enki_core::color::linear_to_srgb;
use rawler::RawImage;
use rawler::decoders::{Decoder, RawDecodeParams};
use rawler::imgop::develop::{Intermediate, ProcessingStep, RawDevelop};
use rawler::imgop::xyz::Illuminant;
use rawler::rawsource::RawSource;
use rayon::prelude::*;

use crate::decode::{check_size, finish};
use crate::{DecodedImage, ImageFormat, ImageMetadata, SourcePixels, metadata};

/// Display P3 (D65) primaries to XYZ.
const P3_TO_XYZ: [[f32; 3]; 3] = [
    [0.486_570_95, 0.265_667_7, 0.198_217_29],
    [0.228_974_56, 0.691_738_5, 0.079_286_92],
    [0.0, 0.045_113_38, 1.043_944_4],
];

fn describe(e: impl std::fmt::Display) -> String {
    let text = e.to_string();
    let quoted: Vec<&str> = text.split('\'').skip(1).step_by(2).take(2).collect();
    match quoted[..] {
        [model, make] if text.contains("Unknown camera") => {
            format!("RAW files from the {make} {model} are not supported yet.")
        }
        _ => format!("The RAW file could not be read: {text}"),
    }
}

fn read_metadata(bytes: &[u8], dec: &dyn Decoder, src: &RawSource) -> ImageMetadata {
    let mut meta = metadata::read(bytes);
    let Ok(md) = dec.raw_metadata(src, &RawDecodeParams::default()) else {
        return meta;
    };
    let ratio = |r: &rawler::formats::tiff::Rational| r.n as f32 / r.d.max(1) as f32;
    let x = &md.exif;
    meta.camera_model
        .get_or_insert_with(|| md.model.trim().to_string());
    if meta.lens_model.is_none() {
        meta.lens_model = x.lens_model.clone();
    }
    if meta.focal_length.is_none() {
        meta.focal_length = x.focal_length.as_ref().map(|r| format!("{}mm", ratio(r)));
    }
    if meta.aperture.is_none() {
        meta.aperture = x.fnumber.as_ref().map(|r| format!("f/{}", ratio(r)));
    }
    if meta.shutter_speed.is_none() {
        meta.shutter_speed = x.exposure_time.as_ref().map(|r| {
            let s = ratio(r);
            if s > 0.0 && s < 0.5 {
                format!("1/{}s", (1.0 / s).round())
            } else {
                format!("{s}s")
            }
        });
    }
    if meta.iso.is_none() {
        meta.iso = x.iso_speed_ratings.map(u32::from);
    }
    if let Some(o) = x.orientation {
        meta.orientation = o;
    }
    meta
}

fn embedded(dec: &dyn Decoder, src: &RawSource) -> Option<(u32, u32, Vec<u8>)> {
    let p = RawDecodeParams::default();
    let image = [
        dec.preview_image(src, &p),
        dec.full_image(src, &p),
        dec.thumbnail_image(src, &p),
    ]
    .into_iter()
    .filter_map(|r| r.ok().flatten())
    .max_by_key(|i| i.width() as u64 * i.height() as u64)?;
    let rgb = image.to_rgb8();
    Some((rgb.width(), rgb.height(), rgb.into_raw()))
}

/// Decodes only the camera's embedded JPEG.
pub fn preview(bytes: &[u8]) -> Result<DecodedImage, String> {
    let src = RawSource::new_from_slice(bytes);
    let dec = rawler::get_decoder(&src).map_err(describe)?;
    let meta = read_metadata(bytes, dec.as_ref(), &src);
    let (w, h, rgb) = embedded(dec.as_ref(), &src)
        .ok_or_else(|| "The RAW file has no embedded preview.".to_string())?;
    check_size(w as u64, h as u64)?;
    Ok(finish(
        ImageFormat::Raw,
        meta,
        w,
        h,
        SourcePixels::Rgb8(rgb),
        false,
    ))
}

/// Demosaics and converts to 16-bit Display P3 with a gentle base exposure.
pub fn develop(bytes: &[u8]) -> Result<DecodedImage, String> {
    let src = RawSource::new_from_slice(bytes);
    let dec = rawler::get_decoder(&src).map_err(describe)?;
    let raw = dec
        .raw_image(&src, &RawDecodeParams::default(), false)
        .map_err(describe)?;
    check_size(raw.width as u64, raw.height as u64)?;
    let mut meta = read_metadata(bytes, dec.as_ref(), &src);
    if meta.orientation <= 1 {
        meta.orientation = raw.orientation.to_u16().max(1);
    }

    let camera = RawDevelop::new_with(&[
        ProcessingStep::Rescale,
        ProcessingStep::Demosaic,
        ProcessingStep::FujiRotate,
        ProcessingStep::CropActiveArea,
        ProcessingStep::CropDefault,
    ])
    .develop_intermediate(&raw)
    .map_err(describe)?;
    let color = CameraColor::new(&raw);
    let limits = raw_wb_limit(&color.wb);
    let (dim, linear): (_, Vec<[f32; 3]>) = match camera {
        Intermediate::Monochrome(p) => {
            let d = p.dim();
            (d, p.data.into_par_iter().map(|v| [v; 3]).collect())
        }
        Intermediate::ThreeColor(p) => {
            let d = p.dim();
            let px = p.data.into_par_iter();
            (
                d,
                px.map(|v| color.apply([v[0], v[1], v[2], 0.0], limits))
                    .collect(),
            )
        }
        Intermediate::FourColor(p) => {
            let d = p.dim();
            (
                d,
                p.data
                    .into_par_iter()
                    .map(|v| color.apply(v, limits))
                    .collect(),
            )
        }
    };
    if linear.len() != dim.w * dim.h {
        return Err("The RAW file's pixel data is incomplete.".to_string());
    }

    let gain = base_gain(&linear, embedded(dec.as_ref(), &src).map(|p| p.2));
    let curve = BaseCurve::new(gain);
    let mut out = vec![0u16; linear.len() * 3];
    out.par_chunks_mut(3)
        .zip(linear.par_iter())
        .for_each(|(o, p)| {
            for c in 0..3 {
                o[c] = curve.encode(p[c]);
            }
        });
    Ok(finish(
        ImageFormat::Raw,
        meta,
        dim.w as u32,
        dim.h as u32,
        SourcePixels::Rgb16(out),
        true,
    ))
}

/// Camera-native to Display P3 conversion including as-shot white balance.
struct CameraColor {
    wb: [f32; 4],
    to_p3: [[f32; 4]; 3],
}

fn raw_wb_limit(wb: &[f32; 4]) -> f32 {
    wb.iter()
        .copied()
        .filter(|v| *v > 0.0)
        .fold(f32::MAX, f32::min)
}

impl CameraColor {
    fn new(raw: &RawImage) -> Self {
        let g = raw.wb_coeffs[1];
        let mut wb = raw.wb_coeffs.map(|v| v / g);
        if !(wb[0].is_finite() && wb[1].is_finite() && wb[2].is_finite()) || g <= 0.0 {
            wb = [1.0; 4];
        }
        if !wb[3].is_finite() || wb[3] <= 0.0 {
            wb[3] = 1.0;
        }
        let matrix = raw
            .color_matrix_find_first([
                Illuminant::D65,
                Illuminant::D55,
                Illuminant::D50,
                Illuminant::D75,
                Illuminant::Daylight,
                Illuminant::Flash,
                Illuminant::B,
                Illuminant::C,
                Illuminant::A,
            ])
            .map(|(_, m)| m)
            .unwrap_or_default();
        let rows = matrix.len() / 3;
        let mut to_p3 = [[0.0; 4]; 3];
        for (i, row) in to_p3.iter_mut().enumerate() {
            row[i] = 1.0;
        }
        if (3..=4).contains(&rows) {
            let mut p3_to_cam = [[0.0_f32; 3]; 4];
            for (r, out) in p3_to_cam.iter_mut().enumerate().take(rows) {
                for (c, v) in out.iter_mut().enumerate() {
                    *v = (0..3).map(|k| matrix[r * 3 + k] * P3_TO_XYZ[k][c]).sum();
                }
                let sum: f32 = out.iter().sum();
                if sum.abs() > 1e-6 {
                    out.iter_mut().for_each(|v| *v /= sum);
                }
            }
            if let Some(inv) = pseudo_inverse(&p3_to_cam) {
                to_p3 = inv;
            }
        }
        Self { wb, to_p3 }
    }

    #[inline]
    fn apply(&self, v: [f32; 4], limit: f32) -> [f32; 3] {
        let b: [f32; 4] = std::array::from_fn(|i| (v[i] * self.wb[i]).min(limit.max(1.0)));
        std::array::from_fn(|r| {
            let m = &self.to_p3[r];
            m[0] * b[0] + m[1] * b[1] + m[2] * b[2] + m[3] * b[3]
        })
    }
}

/// `(MᵀM)⁻¹Mᵀ` for a 4×3 matrix.
fn pseudo_inverse(m: &[[f32; 3]; 4]) -> Option<[[f32; 4]; 3]> {
    let mut a = [[0.0_f32; 3]; 3];
    for (i, row) in a.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = m.iter().map(|r| r[i] * r[j]).sum();
        }
    }
    let cof = |r: usize, c: usize| {
        let (r1, r2, c1, c2) = ((r + 1) % 3, (r + 2) % 3, (c + 1) % 3, (c + 2) % 3);
        a[r1][c1] * a[r2][c2] - a[r1][c2] * a[r2][c1]
    };
    let det = a[0][0] * cof(0, 0) + a[0][1] * cof(0, 1) + a[0][2] * cof(0, 2);
    if det.abs() < 1e-9 {
        return None;
    }
    let inv: [[f32; 3]; 3] = std::array::from_fn(|r| std::array::from_fn(|c| cof(c, r) / det));
    Some(std::array::from_fn(|r| {
        std::array::from_fn(|c| (0..3).map(|k| inv[r][k] * m[c][k]).sum())
    }))
}

/// Exposure that brings the linear develop to the brightness of the camera's own JPEG.
fn base_gain(linear: &[[f32; 3]], jpeg: Option<Vec<u8>>) -> f32 {
    let median = |mut v: Vec<f32>| {
        if v.is_empty() {
            return 0.0;
        }
        let mid = v.len() / 2;
        *v.select_nth_unstable_by(mid, f32::total_cmp).1
    };
    let step = (linear.len() / 40_000).max(1);
    let own = median(linear.iter().step_by(step).map(|p| p[1].max(0.0)).collect());
    let target = jpeg.map_or(0.16, |j| {
        let step = (j.len() / 3 / 40_000).max(1);
        median(
            j.as_chunks::<3>()
                .0
                .iter()
                .step_by(step)
                .map(|p| enki_core::color::srgb_to_linear(p[1] as f32 / 255.0))
                .collect(),
        )
    });
    if own < 1e-4 || target < 1e-4 {
        return 1.0;
    }
    (target / own).clamp(1.0, 5.6)
}

/// Linear below the knee, then compresses so sensor white lands on display white.
struct BaseCurve {
    gain: f32,
    span: f32,
}

impl BaseCurve {
    const KNEE: f32 = 0.45;

    fn new(gain: f32) -> Self {
        Self {
            gain,
            span: ((gain - Self::KNEE) / (1.0 - Self::KNEE)).max(1.0),
        }
    }

    #[inline]
    fn encode(&self, v: f32) -> u16 {
        let y = v * self.gain;
        let y = if y > Self::KNEE {
            let t = (y - Self::KNEE) / (1.0 - Self::KNEE);
            let c = t * (1.0 + t / (self.span * self.span)) / (1.0 + t);
            let c = if self.span > 1.0 { c } else { t };
            Self::KNEE + (1.0 - Self::KNEE) * c
        } else {
            y
        };
        (linear_to_srgb(y) * 65_535.0 + 0.5) as u16
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_curve_is_monotonic_and_maps_white_to_white() {
        for gain in [1.0, 1.6, 4.0] {
            let c = BaseCurve::new(gain);
            assert!(c.encode(1.0) >= 65_400, "{}", c.encode(1.0));
            let v: Vec<u16> = (0..=100).map(|i| c.encode(i as f32 / 100.0)).collect();
            assert!(v.windows(2).all(|w| w[1] >= w[0]));
        }
        let c = BaseCurve::new(2.0);
        let want = (linear_to_srgb(0.2) * 65_535.0) as i32;
        assert!((c.encode(0.1) as i32 - want).abs() < 2);
    }

    #[test]
    fn pseudo_inverse_inverts_three_color_matrices() {
        let m = [[0.8, 0.1, 0.1], [0.2, 0.7, 0.1], [0.0, 0.3, 0.7], [0.0; 3]];
        let inv = pseudo_inverse(&m).unwrap();
        for (r, row) in inv.iter().enumerate() {
            for c in 0..3 {
                let v: f32 = row.iter().zip(&m).map(|(a, b)| a * b[c]).sum();
                assert!((v - if r == c { 1.0 } else { 0.0 }).abs() < 1e-4);
            }
        }
    }
}
