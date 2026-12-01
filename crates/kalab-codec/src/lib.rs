//! Pure-Rust image decoding (JPEG, PNG, WebP), EXIF metadata + orientation, encoding, and demo photo generator.

pub mod recipe_io;

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use image_webp::WebPDecoder;
use jpeg_encoder::{ColorType, Encoder as JpegEncoder};
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

/// Supported input container categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Jpeg,
    Png,
    WebP,
    Tiff,
    Raw,
}

impl ImageFormat {
    /// Detect format from file extension (case-insensitive).
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "jpg" | "jpeg" => Some(Self::Jpeg),
            "png" => Some(Self::Png),
            "webp" => Some(Self::WebP),
            "tif" | "tiff" => Some(Self::Tiff),
            "dng" | "cr2" | "cr3" | "nef" | "arw" | "raf" | "orf" | "rw2" => Some(Self::Raw),
            _ => None,
        }
    }

    /// Sniffs image container from leading magic bytes.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
            return Some(Self::Jpeg);
        }
        if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
            return Some(Self::Png);
        }
        if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            return Some(Self::WebP);
        }
        None
    }

    pub const fn is_supported_m1(self) -> bool {
        matches!(self, Self::Jpeg | Self::Png | Self::WebP)
    }
}

/// Compact decoded source storage to keep 24 MP working RAM within the PRD budget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourcePixels {
    Rgba8(Vec<u8>),
    Rgb16(Vec<u16>),
}

/// Decoded image metadata extracted from headers/EXIF.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImageMetadata {
    pub width: u32,
    pub height: u32,
    pub camera_model: Option<String>,
    pub lens_model: Option<String>,
    pub focal_length: Option<String>,
    pub aperture: Option<String>,
    pub shutter_speed: Option<String>,
    pub iso: Option<u32>,
    pub orientation: u16,
}

impl ImageMetadata {
    /// Formats a concise one-line EXIF summary for Kalab's top bar.
    pub fn summary_line(&self) -> String {
        let mut parts = vec![format!("{}×{}", self.width, self.height)];
        if let Some(f) = &self.focal_length {
            parts.push(f.clone());
        }
        if let Some(ap) = &self.aperture {
            parts.push(ap.clone());
        }
        if let Some(sh) = &self.shutter_speed {
            parts.push(sh.clone());
        }
        if let Some(iso) = self.iso {
            parts.push(format!("ISO {iso}"));
        }
        parts.join(" · ")
    }
}

/// Decoded source image ready for proxy generation and on-demand tile processing.
#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub format: ImageFormat,
    pub metadata: ImageMetadata,
    pub pixels: SourcePixels,
}

impl DecodedImage {
    /// Approximate heap byte footprint of the compact source pixel store.
    pub fn pixel_bytes(&self) -> usize {
        match &self.pixels {
            SourcePixels::Rgba8(buf) => buf.len(),
            SourcePixels::Rgb16(buf) => buf.len() * std::mem::size_of::<u16>(),
        }
    }
}

/// Export output format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportFormat {
    #[default]
    Jpeg,
    Png,
}

/// Settings for exporting a rendered image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportOptions {
    pub format: ExportFormat,
    /// JPEG quality `50..=100` (default `92`).
    pub quality: u8,
    /// Optional maximum long-edge pixel limit (`None` = native full resolution).
    pub max_long_edge: Option<u32>,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            format: ExportFormat::Jpeg,
            quality: 92,
            max_long_edge: None,
        }
    }
}

/// Decodes a JPEG, PNG, or WebP file from disk into compact `DecodedImage` with EXIF orientation applied.
pub fn decode_image(path: &Path) -> Result<DecodedImage, String> {
    let bytes = fs::read(path).map_err(|e| format!("cannot open '{}': {e}", path.display()))?;
    let format = ImageFormat::from_bytes(&bytes)
        .or_else(|| ImageFormat::from_path(path))
        .ok_or_else(|| format!("unsupported image format: '{}'", path.display()))?;

    decode_bytes(&bytes, format)
}

/// Decodes image bytes of a known format.
pub fn decode_bytes(bytes: &[u8], format: ImageFormat) -> Result<DecodedImage, String> {
    let mut meta = parse_exif(bytes);
    match format {
        ImageFormat::Jpeg => {
            let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
            let mut decoder = JpegDecoder::new_with_options(Cursor::new(bytes), options);
            let rgba = decoder
                .decode()
                .map_err(|e| format!("JPEG decode error: {e:?}"))?;
            let (w, h) = decoder
                .dimensions()
                .ok_or_else(|| "JPEG missing dimensions".to_string())?;
            let (w, h, rgba) = apply_exif_orientation(w as u32, h as u32, rgba, meta.orientation);
            meta.width = w;
            meta.height = h;
            Ok(DecodedImage {
                format,
                metadata: meta,
                pixels: SourcePixels::Rgba8(rgba),
            })
        }
        ImageFormat::Png => {
            let mut decoder = png::Decoder::new(Cursor::new(bytes));
            decoder
                .set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
            let mut reader = decoder
                .read_info()
                .map_err(|e| format!("PNG header error: {e}"))?;
            let buf_size = reader
                .output_buffer_size()
                .ok_or_else(|| "PNG buffer size overflow".to_string())?;
            let mut buf = vec![0u8; buf_size];
            let info = reader
                .next_frame(&mut buf)
                .map_err(|e| format!("PNG decode error: {e}"))?;
            let raw = &buf[..info.buffer_size()];
            let rgba = expand_to_rgba8(raw, info.color_type, info.width, info.height)?;
            meta.width = info.width;
            meta.height = info.height;
            Ok(DecodedImage {
                format,
                metadata: meta,
                pixels: SourcePixels::Rgba8(rgba),
            })
        }
        ImageFormat::WebP => {
            let mut decoder = WebPDecoder::new(Cursor::new(bytes))
                .map_err(|e| format!("WebP header error: {e}"))?;
            let (w, h) = decoder.dimensions();
            let has_alpha = decoder.has_alpha();
            let bpp = if has_alpha { 4 } else { 3 };
            let mut raw = vec![0u8; (w as usize) * (h as usize) * bpp];
            decoder
                .read_image(&mut raw)
                .map_err(|e| format!("WebP decode error: {e}"))?;
            let rgba = if has_alpha { raw } else { rgb8_to_rgba8(&raw) };
            meta.width = w;
            meta.height = h;
            Ok(DecodedImage {
                format,
                metadata: meta,
                pixels: SourcePixels::Rgba8(rgba),
            })
        }
        ImageFormat::Tiff | ImageFormat::Raw => {
            Err("TIFF/Camera RAW decoding arrives in M3 (see docs/ROADMAP.md)".to_string())
        }
    }
}

/// Encodes an RGBA8 buffer to JPEG or PNG on disk.
pub fn encode_image(
    path: &Path,
    width: u32,
    height: u32,
    rgba: &[u8],
    options: ExportOptions,
) -> Result<(), String> {
    if rgba.len() != (width as usize) * (height as usize) * 4 {
        return Err("encode buffer size mismatch".to_string());
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| format!("cannot create output folder: {e}"))?;
    }

    match options.format {
        ExportFormat::Jpeg => {
            let mut rgb = Vec::with_capacity((width as usize) * (height as usize) * 3);
            for &[r, g, b, _] in rgba.as_chunks::<4>().0 {
                rgb.push(r);
                rgb.push(g);
                rgb.push(b);
            }
            let file = fs::File::create(path)
                .map_err(|e| format!("cannot create '{}': {e}", path.display()))?;
            let encoder = JpegEncoder::new(file, options.quality.clamp(50, 100));
            encoder
                .encode(&rgb, width as u16, height as u16, ColorType::Rgb)
                .map_err(|e| format!("JPEG encode error: {e}"))
        }
        ExportFormat::Png => {
            let file = fs::File::create(path)
                .map_err(|e| format!("cannot create '{}': {e}", path.display()))?;
            let mut encoder = png::Encoder::new(file, width, height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_compression(png::Compression::Fast);
            let mut writer = encoder
                .write_header()
                .map_err(|e| format!("PNG header write error: {e}"))?;
            writer
                .write_image_data(rgba)
                .map_err(|e| format!("PNG write error: {e}"))
        }
    }
}

/// Lists supported image files in the same directory as `path`, sorted by filename.
pub fn list_sibling_images(path: &Path) -> Vec<PathBuf> {
    let dir = if path.is_dir() {
        path
    } else {
        match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        }
    };
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.is_file() && ImageFormat::from_path(p).is_some_and(ImageFormat::is_supported_m1)
        })
        .collect();
    files.sort();
    files
}

/// Decodes a photo and downscales it to a crisp RGBA8 thumbnail fitting within `max_w × max_h`.
pub fn decode_thumbnail(
    path: &Path,
    max_w: u32,
    max_h: u32,
) -> Result<(u32, u32, Vec<u8>), String> {
    let decoded = decode_image(path)?;
    let SourcePixels::Rgba8(ref rgba) = decoded.pixels else {
        return Err("unsupported 16-bit thumbnail source".to_string());
    };
    Ok(downsample_rgba8_thumb(
        rgba,
        decoded.metadata.width,
        decoded.metadata.height,
        max_w.max(8),
        max_h.max(8),
    ))
}

/// Fast aspect-preserving area-averaged RGBA8 thumbnail downscaler.
pub fn downsample_rgba8_thumb(
    rgba: &[u8],
    src_w: u32,
    src_h: u32,
    max_w: u32,
    max_h: u32,
) -> (u32, u32, Vec<u8>) {
    if src_w == 0 || src_h == 0 {
        return (1, 1, vec![0, 0, 0, 255]);
    }
    let scale = (max_w as f32 / src_w as f32)
        .min(max_h as f32 / src_h as f32)
        .min(1.0);
    let dst_w = ((src_w as f32 * scale).round() as u32).max(1);
    let dst_h = ((src_h as f32 * scale).round() as u32).max(1);
    if dst_w == src_w && dst_h == src_h {
        return (dst_w, dst_h, rgba.to_vec());
    }
    let mut out = vec![0u8; (dst_w as usize) * (dst_h as usize) * 4];
    let sx_scale = src_w as f32 / dst_w as f32;
    let sy_scale = src_h as f32 / dst_h as f32;

    for y in 0..(dst_h as usize) {
        let sy0 = ((y as f32 * sy_scale).floor() as usize).min(src_h as usize - 1);
        let sy1 = (((y + 1) as f32 * sy_scale).ceil() as usize).clamp(sy0 + 1, src_h as usize);
        for x in 0..(dst_w as usize) {
            let sx0 = ((x as f32 * sx_scale).floor() as usize).min(src_w as usize - 1);
            let sx1 = (((x + 1) as f32 * sx_scale).ceil() as usize).clamp(sx0 + 1, src_w as usize);
            let mut r = 0u32;
            let mut g = 0u32;
            let mut b = 0u32;
            let mut count = 0u32;
            // Subsample stride for very large images so filmstrip thumbnails decode quickly.
            let step_y = ((sy1 - sy0) / 4).max(1);
            let step_x = ((sx1 - sx0) / 4).max(1);
            let mut yy = sy0;
            while yy < sy1 {
                let row_off = yy * (src_w as usize) * 4;
                let mut xx = sx0;
                while xx < sx1 {
                    let i = row_off + xx * 4;
                    r += rgba[i] as u32;
                    g += rgba[i + 1] as u32;
                    b += rgba[i + 2] as u32;
                    count += 1;
                    xx += step_x;
                }
                yy += step_y;
            }
            let c = count.max(1);
            let o = (y * (dst_w as usize) + x) * 4;
            out[o] = (r / c) as u8;
            out[o + 1] = (g / c) as u8;
            out[o + 2] = (b / c) as u8;
            out[o + 3] = 255;
        }
    }
    (dst_w, dst_h, out)
}

/// Generates a rich photographic golden-hour alpine lake scene for `--screenshot` and `--bench-startup`.
///
/// Includes deep blue zenith sky, warm amber sunset glow, crimson/magenta clouds, emerald pines,
/// sunlit stone ridges, and shimmering aqua lake reflections so Light, WB, HSL, and LUT controls
/// visibly respond across every color band.
pub fn generate_demo_image(width: u32, height: u32) -> DecodedImage {
    let w = width.max(64);
    let h = height.max(64);
    let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];

    let wf = w as f32;
    let hf = h as f32;
    let horizon = 0.57_f32;
    let sun_x = 0.64_f32;
    let sun_y = 0.44_f32;

    for y in 0..h {
        let ny = y as f32 / hf;
        for x in 0..w {
            let nx = x as f32 / wf;
            let [r, g, b] = eval_demo_scene(nx, ny, horizon, sun_x, sun_y);
            let idx = ((y as usize) * (w as usize) + (x as usize)) * 4;
            rgba[idx] = (r.clamp(0.0, 1.0) * 255.0).round() as u8;
            rgba[idx + 1] = (g.clamp(0.0, 1.0) * 255.0).round() as u8;
            rgba[idx + 2] = (b.clamp(0.0, 1.0) * 255.0).round() as u8;
            rgba[idx + 3] = 255;
        }
    }

    DecodedImage {
        format: ImageFormat::Png,
        metadata: ImageMetadata {
            width: w,
            height: h,
            camera_model: Some("Kalab Reference".to_string()),
            lens_model: Some("35mm f/1.8".to_string()),
            focal_length: Some("35mm".to_string()),
            aperture: Some("f/2.8".to_string()),
            shutter_speed: Some("1/500s".to_string()),
            iso: Some(100),
            orientation: 1,
        },
        pixels: SourcePixels::Rgba8(rgba),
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

fn expand_to_rgba8(
    raw: &[u8],
    color_type: png::ColorType,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, String> {
    let count = (width as usize) * (height as usize);
    match color_type {
        png::ColorType::Rgba => Ok(raw.to_vec()),
        png::ColorType::Rgb => Ok(rgb8_to_rgba8(raw)),
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity(count * 4);
            for &y in raw {
                out.extend_from_slice(&[y, y, y, 255]);
            }
            Ok(out)
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity(count * 4);
            for &[y, a] in raw.as_chunks::<2>().0 {
                out.extend_from_slice(&[y, y, y, a]);
            }
            Ok(out)
        }
        other => Err(format!("unsupported PNG color type: {other:?}")),
    }
}

fn rgb8_to_rgba8(rgb: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity((rgb.len() / 3) * 4);
    for &[r, g, b] in rgb.as_chunks::<3>().0 {
        out.extend_from_slice(&[r, g, b, 255]);
    }
    out
}

fn parse_exif(bytes: &[u8]) -> ImageMetadata {
    let mut meta = ImageMetadata {
        orientation: 1,
        ..Default::default()
    };
    let mut cursor = Cursor::new(bytes);
    let Ok(exif) = exif::Reader::new().read_from_container(&mut cursor) else {
        return meta;
    };
    if let Some(f) = exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)
        && let Some(v) = f.value.get_uint(0)
    {
        meta.orientation = v as u16;
    }
    if let Some(f) = exif.get_field(exif::Tag::Model, exif::In::PRIMARY) {
        meta.camera_model = Some(f.display_value().to_string().trim_matches('"').to_string());
    }
    if let Some(f) = exif.get_field(exif::Tag::LensModel, exif::In::PRIMARY) {
        meta.lens_model = Some(f.display_value().to_string().trim_matches('"').to_string());
    }
    if let Some(f) = exif.get_field(exif::Tag::FocalLength, exif::In::PRIMARY) {
        meta.focal_length = Some(format!("{}mm", f.display_value()));
    }
    if let Some(f) = exif.get_field(exif::Tag::FNumber, exif::In::PRIMARY) {
        meta.aperture = Some(format!("f/{}", f.display_value()));
    }
    if let Some(f) = exif.get_field(exif::Tag::ExposureTime, exif::In::PRIMARY) {
        meta.shutter_speed = Some(format!("{}s", f.display_value()));
    }
    if let Some(f) = exif.get_field(exif::Tag::PhotographicSensitivity, exif::In::PRIMARY)
        && let Some(v) = f.value.get_uint(0)
    {
        meta.iso = Some(v);
    }
    meta
}

fn apply_exif_orientation(w: u32, h: u32, rgba: Vec<u8>, orientation: u16) -> (u32, u32, Vec<u8>) {
    if orientation <= 1 || orientation > 8 {
        return (w, h, rgba);
    }
    let uw = w as usize;
    let uh = h as usize;
    let (nw, nh) = if matches!(orientation, 5..=8) {
        (uh, uw)
    } else {
        (uw, uh)
    };
    let mut out = vec![0u8; nw * nh * 4];
    for y in 0..uh {
        for x in 0..uw {
            let (dx, dy) = match orientation {
                2 => (uw - 1 - x, y),
                3 => (uw - 1 - x, uh - 1 - y),
                4 => (x, uh - 1 - y),
                5 => (y, x),
                6 => (uh - 1 - y, x),
                7 => (uh - 1 - y, uw - 1 - x),
                8 => (y, uw - 1 - x),
                _ => (x, y),
            };
            let src = (y * uw + x) * 4;
            let dst = (dy * nw + dx) * 4;
            out[dst..dst + 4].copy_from_slice(&rgba[src..src + 4]);
        }
    }
    (nw as u32, nh as u32, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_standard_and_raw_extensions() {
        assert_eq!(
            ImageFormat::from_path(Path::new("shot.JPG")),
            Some(ImageFormat::Jpeg)
        );
        assert_eq!(
            ImageFormat::from_path(Path::new("frame.cr3")),
            Some(ImageFormat::Raw)
        );
        assert_eq!(ImageFormat::from_path(Path::new("notes.txt")), None);
    }

    #[test]
    fn png_and_jpeg_round_trip() {
        let demo = generate_demo_image(96, 64);
        let SourcePixels::Rgba8(ref px) = demo.pixels else {
            panic!("expected rgba8");
        };
        let dir = std::env::temp_dir().join("kalab_codec_test");
        let png_path = dir.join("test.png");
        let jpg_path = dir.join("test.jpg");

        encode_image(
            &png_path,
            demo.metadata.width,
            demo.metadata.height,
            px,
            ExportOptions {
                format: ExportFormat::Png,
                ..Default::default()
            },
        )
        .expect("png encode");
        let dec_png = decode_image(&png_path).expect("png decode");
        assert_eq!(dec_png.metadata.width, 96);
        assert_eq!(dec_png.metadata.height, 64);
        assert_eq!(dec_png.pixels, demo.pixels);

        encode_image(
            &jpg_path,
            demo.metadata.width,
            demo.metadata.height,
            px,
            ExportOptions::default(),
        )
        .expect("jpg encode");
        let dec_jpg = decode_image(&jpg_path).expect("jpg decode");
        assert_eq!(dec_jpg.metadata.width, 96);
        assert_eq!(dec_jpg.metadata.height, 64);

        let _ = fs::remove_dir_all(&dir);
    }
}
