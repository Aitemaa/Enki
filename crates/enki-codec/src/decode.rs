//! Container dispatch and pixel normalization to packed RGB.

use std::fs;
use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use image_webp::WebPDecoder;
use tiff::ColorType as TiffColor;
use tiff::decoder::{Decoder as TiffDecoder, DecodingResult, Limits};
use tiff::tags::Tag;
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

use crate::metadata::{self, orient};
use crate::{DecodedImage, ImageFormat, ImageMetadata, SourcePixels, icc, raw};

/// Largest accepted photo, so a corrupt header cannot exhaust memory.
const MAX_PIXELS: u64 = 400_000_000;

fn detect(path: &Path, bytes: &[u8]) -> Result<ImageFormat, String> {
    match ImageFormat::from_path(path) {
        Some(ImageFormat::Raw) => Ok(ImageFormat::Raw),
        by_name => ImageFormat::from_bytes(bytes)
            .or(by_name)
            .ok_or_else(|| "This file type is not supported.".to_string()),
    }
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|e| format!("Cannot open '{}': {e}", path.display()))
}

/// Third-party decoders may panic on corrupt files; report that as an ordinary error.
fn guarded<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(f))
        .unwrap_or_else(|_| Err("The file is damaged or uses an unsupported variant.".to_string()))
}

/// Decodes a photo with orientation and color profile applied.
pub fn decode_image(path: &Path) -> Result<DecodedImage, String> {
    let bytes = read(path)?;
    let format = detect(path, &bytes)?;
    decode_bytes(&bytes, format)
}

/// Embedded camera preview of a RAW file, available long before the full develop finishes.
pub fn decode_preview(path: &Path) -> Option<DecodedImage> {
    if ImageFormat::from_path(path) != Some(ImageFormat::Raw) {
        return None;
    }
    let bytes = read(path).ok()?;
    guarded(|| raw::preview(&bytes)).ok()
}

/// Decodes image bytes of a known format.
pub fn decode_bytes(bytes: &[u8], format: ImageFormat) -> Result<DecodedImage, String> {
    if format == ImageFormat::Raw {
        return guarded(|| raw::develop(bytes));
    }
    guarded(|| {
        let mut meta = metadata::read(bytes);
        let (w, h, pixels, profile) = match format {
            ImageFormat::Jpeg => {
                meta.incomplete = jpeg_is_cut_off(bytes);
                jpeg(bytes)?
            }
            ImageFormat::Png => png(bytes)?,
            ImageFormat::WebP => webp(bytes)?,
            _ => tiff(bytes, &mut meta)?,
        };
        let samples = match &pixels {
            SourcePixels::Rgb8(d) => d.len(),
            SourcePixels::Rgb16(d) => d.len(),
        };
        if w == 0 || h == 0 || samples != w as usize * h as usize * 3 {
            return Err("The file's pixel data is incomplete.".to_string());
        }
        let (pixels, wide_gamut) = icc::normalize(pixels, profile.as_deref());
        Ok(finish(format, meta, w, h, pixels, wide_gamut))
    })
}

pub(crate) fn finish(
    format: ImageFormat,
    mut meta: ImageMetadata,
    w: u32,
    h: u32,
    pixels: SourcePixels,
    wide_gamut: bool,
) -> DecodedImage {
    let (w, h, pixels) = match pixels {
        SourcePixels::Rgb8(d) => {
            let (w, h, d) = orient(w, h, d, meta.orientation);
            (w, h, SourcePixels::Rgb8(d))
        }
        SourcePixels::Rgb16(d) => {
            let (w, h, d) = orient(w, h, d, meta.orientation);
            (w, h, SourcePixels::Rgb16(d))
        }
    };
    meta.width = w;
    meta.height = h;
    DecodedImage {
        format,
        metadata: meta,
        pixels,
        wide_gamut,
    }
}

pub(crate) fn check_size(w: u64, h: u64) -> Result<(), String> {
    match w.checked_mul(h) {
        Some(n) if n > 0 && n <= MAX_PIXELS => Ok(()),
        _ => Err(format!("The photo is too large to open ({w}×{h}).")),
    }
}

type Raster = (u32, u32, SourcePixels, Option<Vec<u8>>);

fn jpeg_options() -> DecoderOptions {
    DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGB)
        .set_max_width(65_535)
        .set_max_height(65_535)
}

/// Whether the main image reaches its end marker; embedded thumbnails do not count.
fn jpeg_has_end(bytes: &[u8]) -> bool {
    if bytes.ends_with(&[0xFF, 0xD9]) {
        return true;
    }
    let mut at = 2;
    while let Some(skip) = bytes
        .get(at..)
        .and_then(|b| b.iter().position(|&v| v == 0xFF))
    {
        at += skip;
        at += match bytes.get(at + 1) {
            Some(0xD9) => return true,
            Some(0xFF) => 1,
            Some(0x00 | 0x01 | 0xD0..=0xD7) => 2,
            _ => match bytes.get(at + 2..at + 4) {
                Some(n) => 2 + u16::from_be_bytes([n[0], n[1]]) as usize,
                None => return false,
            },
        };
    }
    false
}

/// Some writers omit the end marker, so only files that also lack pixel data count as cut off.
fn jpeg_is_cut_off(bytes: &[u8]) -> bool {
    if jpeg_has_end(bytes) {
        return false;
    }
    let strict = jpeg_options().set_strict_mode(true);
    bytes.ends_with(&[0; 16])
        || JpegDecoder::new_with_options(Cursor::new(bytes), strict)
            .decode()
            .is_err()
}

fn jpeg(bytes: &[u8]) -> Result<Raster, String> {
    let mut dec = JpegDecoder::new_with_options(Cursor::new(bytes), jpeg_options());
    let fail = |e| format!("The JPEG could not be decoded: {e:?}");
    dec.decode_headers().map_err(fail)?;
    let (w, h) = dec
        .dimensions()
        .ok_or_else(|| "The JPEG has no dimensions.".to_string())?;
    check_size(w as u64, h as u64)?;
    let rgb = dec.decode().map_err(fail)?;
    let profile = dec.icc_profile();
    Ok((w as u32, h as u32, SourcePixels::Rgb8(rgb), profile))
}

/// Drops alpha by compositing encoded samples over white.
fn flatten<T: Copy>(d: &[T], channels: usize, max: f32, make: impl Fn(f32) -> T) -> Vec<T>
where
    f32: From<T>,
{
    let mut out = Vec::with_capacity(d.len() / channels * 3);
    for px in d.chunks_exact(channels) {
        let (rgb, alpha) = match channels {
            1 => ([px[0]; 3], None),
            2 => ([px[0]; 3], Some(px[1])),
            3 => ([px[0], px[1], px[2]], None),
            _ => ([px[0], px[1], px[2]], Some(px[3])),
        };
        match alpha.map(f32::from) {
            Some(a) if a < max => {
                let k = a / max;
                out.extend(rgb.map(|v| make(f32::from(v) * k + max * (1.0 - k))));
            }
            _ => out.extend(rgb),
        }
    }
    out
}

fn flatten8(d: Vec<u8>, channels: usize) -> SourcePixels {
    SourcePixels::Rgb8(if channels == 3 {
        d
    } else {
        flatten(&d, channels, 255.0, |v| (v + 0.5) as u8)
    })
}

fn flatten16(d: Vec<u16>, channels: usize) -> SourcePixels {
    SourcePixels::Rgb16(if channels == 3 {
        d
    } else {
        flatten(&d, channels, 65_535.0, |v| (v + 0.5) as u16)
    })
}

fn png(bytes: &[u8]) -> Result<Raster, String> {
    let fail = |e: png::DecodingError| format!("The PNG could not be decoded: {e}");
    let mut dec = png::Decoder::new(Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND);
    let mut reader = dec.read_info().map_err(fail)?;
    let (w, h) = reader.info().size();
    check_size(w as u64, h as u64)?;
    let profile = reader.info().icc_profile.as_ref().map(|p| p.to_vec());
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| "The PNG is too large to open.".to_string())?;
    let mut buf = vec![0u8; size];
    let info = reader.next_frame(&mut buf).map_err(fail)?;
    buf.truncate(info.buffer_size());
    let channels = info.color_type.samples();
    let pixels = if info.bit_depth == png::BitDepth::Sixteen {
        let wide = buf
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_be_bytes(*b))
            .collect();
        flatten16(wide, channels)
    } else {
        flatten8(buf, channels)
    };
    Ok((w, h, pixels, profile))
}

fn webp(bytes: &[u8]) -> Result<Raster, String> {
    let fail = |e| format!("The WebP could not be decoded: {e}");
    let mut dec = WebPDecoder::new(Cursor::new(bytes)).map_err(fail)?;
    let (w, h) = dec.dimensions();
    check_size(w as u64, h as u64)?;
    let profile = dec.icc_profile().ok().flatten();
    let channels = if dec.has_alpha() { 4 } else { 3 };
    let mut raw = vec![0u8; w as usize * h as usize * channels];
    dec.read_image(&mut raw).map_err(fail)?;
    Ok((w, h, flatten8(raw, channels), profile))
}

fn tiff(bytes: &[u8], meta: &mut ImageMetadata) -> Result<Raster, String> {
    let fail = |e| format!("The TIFF could not be decoded: {e}");
    let mut dec = TiffDecoder::new(Cursor::new(bytes))
        .map_err(fail)?
        .with_limits(Limits::unlimited());
    let (w, h) = dec.dimensions().map_err(fail)?;
    check_size(w as u64, h as u64)?;
    let color = dec.colortype().map_err(fail)?;
    let profile = dec.get_tag_u8_vec(Tag::IccProfile).ok();
    if let Ok(o) = dec.get_tag_u32(Tag::Orientation) {
        meta.orientation = o as u16;
    }
    let planar = dec
        .get_tag_u32(Tag::PlanarConfiguration)
        .is_ok_and(|v| v == 2);
    let (channels, cmyk) = match color {
        TiffColor::Gray(_) => (1, false),
        TiffColor::GrayA(_) => (2, false),
        TiffColor::RGB(_) | TiffColor::YCbCr(_) => (3, false),
        TiffColor::RGBA(_) => (4, false),
        TiffColor::CMYK(_) => (4, true),
        TiffColor::Multiband { num_samples, .. } if num_samples >= 3 => {
            (num_samples as usize, false)
        }
        other => {
            return Err(format!(
                "This TIFF color layout is not supported: {other:?}"
            ));
        }
    };
    if planar && channels > 1 {
        return Err("Planar TIFF files are not supported.".to_string());
    }
    let floats = |d: &mut dyn Iterator<Item = f32>| -> Vec<u16> {
        d.map(|v| (enki_core::color::linear_to_srgb(v) * 65_535.0 + 0.5) as u16)
            .collect()
    };
    let pixels = match dec.read_image().map_err(fail)? {
        DecodingResult::U8(d) if cmyk => SourcePixels::Rgb8(
            d.as_chunks::<4>()
                .0
                .iter()
                .flat_map(|&[c, m, y, k]| {
                    [c, m, y].map(|v| ((255 - v as u32) * (255 - k as u32) / 255) as u8)
                })
                .collect(),
        ),
        DecodingResult::U8(d) => flatten8(d, channels),
        DecodingResult::U16(d) if !cmyk => flatten16(d, channels),
        DecodingResult::F32(d) if !cmyk => flatten16(floats(&mut d.into_iter()), channels),
        DecodingResult::F16(d) if !cmyk => {
            flatten16(floats(&mut d.into_iter().map(f32::from)), channels)
        }
        _ => return Err("This TIFF sample format is not supported.".to_string()),
    };
    Ok((w, h, pixels, profile))
}

/// Decodes a photo and downscales it to an RGB8 thumbnail fitting within `max_w × max_h`.
pub fn decode_thumbnail(
    path: &Path,
    max_w: u32,
    max_h: u32,
) -> Result<(u32, u32, Vec<u8>), String> {
    let decoded = match decode_preview(path) {
        Some(p) => p,
        None => decode_image(path)?,
    };
    Ok(shrink_rgb8(&decoded, max_w.max(8), max_h.max(8)))
}

/// Aspect-preserving area-averaged RGB8 reduction of a decoded photo.
pub fn shrink_rgb8(img: &DecodedImage, max_w: u32, max_h: u32) -> (u32, u32, Vec<u8>) {
    let (w, h) = (img.metadata.width, img.metadata.height);
    match &img.pixels {
        SourcePixels::Rgb8(d) => downsample_rgb8(|i| d[i], w, h, max_w, max_h),
        SourcePixels::Rgb16(d) => downsample_rgb8(|i| (d[i] >> 8) as u8, w, h, max_w, max_h),
    }
}

/// Area-averages samples read through `at` into an RGB8 image no larger than `max_w × max_h`.
pub fn downsample_rgb8(
    at: impl Fn(usize) -> u8,
    src_w: u32,
    src_h: u32,
    max_w: u32,
    max_h: u32,
) -> (u32, u32, Vec<u8>) {
    if src_w == 0 || src_h == 0 {
        return (1, 1, vec![0; 3]);
    }
    let scale = (max_w as f32 / src_w as f32)
        .min(max_h as f32 / src_h as f32)
        .min(1.0);
    let dw = ((src_w as f32 * scale).round() as u32).max(1);
    let dh = ((src_h as f32 * scale).round() as u32).max(1);
    let (sw, sh) = (src_w as usize, src_h as usize);
    let span = |i: u32, d: u32, s: usize| {
        let a = i as usize * s / d as usize;
        let b = ((i as usize + 1) * s).div_ceil(d as usize).clamp(a + 1, s);
        (a, b, ((b - a) / 6).max(1))
    };
    let mut out = Vec::with_capacity(dw as usize * dh as usize * 3);
    for y in 0..dh {
        let (y0, y1, sy) = span(y, dh, sh);
        for x in 0..dw {
            let (x0, x1, sx) = span(x, dw, sw);
            let mut sum = [0u32; 3];
            let mut n = 0;
            for yy in (y0..y1).step_by(sy) {
                for xx in (x0..x1).step_by(sx) {
                    let o = (yy * sw + xx) * 3;
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += at(o + c) as u32;
                    }
                    n += 1;
                }
            }
            out.extend(sum.map(|s| (s / n) as u8));
        }
    }
    (dw, dh, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrupt_and_truncated_files_return_errors_not_panics() {
        for format in [
            ImageFormat::Jpeg,
            ImageFormat::Png,
            ImageFormat::WebP,
            ImageFormat::Tiff,
            ImageFormat::Raw,
        ] {
            for bytes in [
                &b""[..],
                b"II*\0garbage garbage",
                &[0xFF, 0xD8, 0xFF, 0xE0, 0, 4],
            ] {
                assert!(decode_bytes(bytes, format).is_err(), "{format:?}");
            }
        }
    }

    fn encoded(format: crate::ExportFormat) -> Vec<u8> {
        let d = crate::generate_demo_image(320, 200);
        let SourcePixels::Rgb8(rgb) = &d.pixels else {
            panic!()
        };
        let path = std::env::temp_dir().join(format!(
            "enki-cut-{}.{}",
            std::process::id(),
            format.extension()
        ));
        let options = crate::ExportOptions {
            format,
            ..Default::default()
        };
        let pixels = crate::EncodePixels::Rgb8(rgb);
        crate::encode_image(&path, 320, 200, pixels, &options, &[]).unwrap();
        let bytes = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        bytes
    }

    #[test]
    fn cut_off_jpegs_open_but_are_marked_incomplete() {
        let whole = encoded(crate::ExportFormat::Jpeg);
        let incomplete = |bytes: &[u8]| {
            let d = decode_bytes(bytes, ImageFormat::Jpeg).unwrap();
            assert_eq!((d.metadata.width, d.metadata.height), (320, 200));
            d.metadata.incomplete
        };
        assert!(!incomplete(&whole));
        assert!(!incomplete(&whole[..whole.len() - 2]), "only the marker");
        for tail in [&b"trailer"[..], &whole[..whole.len() / 2], &[0; 64]] {
            assert!(!incomplete(&[&whole[..], tail].concat()));
        }
        for part in [30, 50, 90] {
            let cut = &whole[..whole.len() * part / 100];
            assert!(incomplete(cut), "{part}%");
            let mut padded = cut.to_vec();
            padded.resize(whole.len(), 0);
            assert!(incomplete(&padded), "{part}% padded with zeros");
        }

        let mut thumb = vec![0xFF, 0xD8, 0xFF, 0xE1, 0, 8, b'E', b'x', 0xFF, 0xD9, 0, 0];
        thumb.extend(&whole[2..whole.len() / 2]);
        assert!(incomplete(&thumb), "a thumbnail's end marker is not ours");
    }

    #[test]
    fn other_cut_off_formats_are_errors() {
        for (out, format) in [
            (crate::ExportFormat::Png, ImageFormat::Png),
            (crate::ExportFormat::WebP, ImageFormat::WebP),
            (crate::ExportFormat::Tiff, ImageFormat::Tiff),
        ] {
            let whole = encoded(out);
            assert!(decode_bytes(&whole, format).is_ok(), "{format:?}");
            let cut = &whole[..whole.len() / 2];
            assert!(decode_bytes(cut, format).is_err(), "{format:?}");
        }
    }

    #[test]
    fn transparent_pixels_composite_over_white() {
        let SourcePixels::Rgb8(d) = flatten8(vec![10, 20, 30, 0, 10, 20, 30, 255], 4) else {
            panic!()
        };
        assert_eq!(d, [255, 255, 255, 10, 20, 30]);
    }
}
