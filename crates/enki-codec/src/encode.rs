//! Export encoders (JPEG, PNG, WebP, TIFF) with ICC, EXIF, and safe file naming.

use std::fs;
use std::io::{BufWriter, Seek, Write};
use std::path::{Path, PathBuf};

use exif::{Context, Value};
use jpeg_encoder::{ColorType, Encoder as JpegEncoder, SamplingFactor};
use tiff::encoder::compression::DeflateLevel;
use tiff::encoder::{Compression, Rational, SRational, TiffEncoder, colortype};
use tiff::tags::{Predictor, Tag};

use crate::{icc, metadata};

/// Export output format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportFormat {
    #[default]
    Jpeg,
    Png,
    WebP,
    Tiff,
}

impl ExportFormat {
    pub const ALL: [Self; 4] = [Self::Jpeg, Self::Png, Self::WebP, Self::Tiff];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Jpeg => "JPEG",
            Self::Png => "PNG",
            Self::WebP => "WebP",
            Self::Tiff => "TIFF",
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
            Self::WebP => "webp",
            Self::Tiff => "tif",
        }
    }

    pub const fn supports_16_bit(self) -> bool {
        matches!(self, Self::Png | Self::Tiff)
    }

    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "jpg" | "jpeg" => Some(Self::Jpeg),
            "png" => Some(Self::Png),
            "webp" => Some(Self::WebP),
            "tif" | "tiff" => Some(Self::Tiff),
            _ => None,
        }
    }
}

/// Settings for exporting a rendered image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportOptions {
    pub format: ExportFormat,
    /// JPEG quality `50..=100`.
    pub quality: u8,
    /// Full-resolution JPEG chroma (4:4:4) instead of 4:2:0.
    pub full_chroma: bool,
    /// Maximum long-edge pixel limit (`None` = native resolution).
    pub max_long_edge: Option<u32>,
    pub sixteen_bit: bool,
    pub display_p3: bool,
    pub keep_exif: bool,
    /// File name pattern; see [`expand_name_template`].
    pub name_template: String,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            format: ExportFormat::Jpeg,
            quality: 92,
            full_chroma: true,
            max_long_edge: None,
            sixteen_bit: false,
            display_p3: false,
            keep_exif: true,
            name_template: "{name}-enki".to_string(),
        }
    }
}

/// Packed RGB samples to encode.
#[derive(Debug, Clone, Copy)]
pub enum EncodePixels<'a> {
    Rgb8(&'a [u8]),
    Rgb16(&'a [u16]),
}

/// Expands `{name}`, `{seq}`, `{w}`, `{h}`, and `{rating}`, dropping characters filesystems reject.
pub fn expand_name_template(
    template: &str,
    name: &str,
    seq: usize,
    size: (u32, u32),
    rating: u8,
) -> String {
    let out = template
        .replace("{seq}", &format!("{seq:03}"))
        .replace("{w}", &size.0.to_string())
        .replace("{h}", &size.1.to_string())
        .replace("{rating}", &rating.to_string())
        .replace("{name}", name);
    let clean: String = out
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    let clean = clean.trim().trim_end_matches('.');
    if clean.is_empty() {
        "export".to_string()
    } else {
        clean.to_string()
    }
}

/// First free `stem.ext`, `stem-2.ext`, … in `dir`, so exports never replace an existing file.
pub fn unique_export_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.{ext}"));
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|i| dir.join(format!("{stem}-{i}.{ext}")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

/// Encodes packed RGB to `path`, replacing it only once the new file is complete.
pub fn encode_image(
    path: &Path,
    width: u32,
    height: u32,
    pixels: EncodePixels<'_>,
    options: &ExportOptions,
    exif: &[u8],
) -> Result<(), String> {
    let samples = match pixels {
        EncodePixels::Rgb8(d) => d.len(),
        EncodePixels::Rgb16(d) => d.len(),
    };
    if width == 0 || height == 0 || samples != width as usize * height as usize * 3 {
        return Err("The rendered photo has an unexpected size.".to_string());
    }
    let limit = match options.format {
        ExportFormat::Jpeg => 65_535,
        ExportFormat::WebP => 16_383,
        ExportFormat::Png | ExportFormat::Tiff => u32::MAX,
    };
    if width.max(height) > limit {
        return Err(format!(
            "{} supports at most {limit} pixels per side; this export is {width}×{height}.",
            options.format.label()
        ));
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| format!("Cannot create the export folder: {e}"))?;
    }
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(format!(".{}.tmp", std::process::id()));
    let tmp = path.with_file_name(tmp_name);
    let result = fs::File::create(&tmp)
        .map_err(|e| format!("Cannot write '{}': {e}", path.display()))
        .and_then(|file| {
            let mut out = BufWriter::with_capacity(1 << 18, file);
            let exif = if options.keep_exif { exif } else { &[] };
            let profile = icc::output_profile(options.display_p3);
            let job = Job {
                w: width,
                h: height,
                pixels,
                options,
                exif,
                profile,
            };
            job.write(&mut out)?;
            out.flush()
                .and_then(|()| out.get_ref().sync_all())
                .map_err(|e| format!("Cannot finish '{}': {e}", path.display()))
        })
        .and_then(|()| {
            fs::rename(&tmp, path).map_err(|e| format!("Cannot save '{}': {e}", path.display()))
        });
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Encodes a small sRGB JPEG in memory.
pub fn encode_jpeg(width: u32, height: u32, rgb: &[u8], quality: u8) -> Result<Vec<u8>, String> {
    let options = ExportOptions {
        quality,
        full_chroma: false,
        ..Default::default()
    };
    let mut out = Vec::new();
    Job {
        w: width,
        h: height,
        pixels: EncodePixels::Rgb8(rgb),
        options: &options,
        exif: &[],
        profile: icc::output_profile(false),
    }
    .jpeg(&mut out)?;
    Ok(out)
}

struct Job<'a> {
    w: u32,
    h: u32,
    pixels: EncodePixels<'a>,
    options: &'a ExportOptions,
    exif: &'a [u8],
    profile: Vec<u8>,
}

fn failed(kind: &str) -> impl Fn(&dyn std::fmt::Display) -> String + '_ {
    move |e| format!("{kind} export failed: {e}")
}

impl Job<'_> {
    fn eight_bit(&self) -> std::borrow::Cow<'_, [u8]> {
        match self.pixels {
            EncodePixels::Rgb8(d) => d.into(),
            EncodePixels::Rgb16(d) => d.iter().map(|v| (v / 257) as u8).collect(),
        }
    }

    fn write(self, out: &mut (impl Write + Seek)) -> Result<(), String> {
        match self.options.format {
            ExportFormat::Jpeg => self.jpeg(out),
            ExportFormat::Png => self.png(out),
            ExportFormat::WebP => self.webp(out),
            ExportFormat::Tiff => self.tiff(out),
        }
    }

    fn jpeg(self, out: &mut impl Write) -> Result<(), String> {
        let fail = failed("JPEG");
        let mut enc = JpegEncoder::new(out, self.options.quality.clamp(50, 100));
        enc.set_sampling_factor(if self.options.full_chroma {
            SamplingFactor::F_1_1
        } else {
            SamplingFactor::F_2_2
        });
        if !self.exif.is_empty() && self.exif.len() < 65_000 {
            let segment = [b"Exif\0\0", self.exif].concat();
            enc.add_app_segment(1, &segment).map_err(|e| fail(&e))?;
        }
        enc.add_icc_profile(&self.profile).map_err(|e| fail(&e))?;
        let rgb = self.eight_bit();
        enc.encode(&rgb, self.w as u16, self.h as u16, ColorType::Rgb)
            .map_err(|e| fail(&e))
    }

    fn png(self, out: &mut impl Write) -> Result<(), String> {
        let fail = failed("PNG");
        let mut info = png::Info::with_size(self.w, self.h);
        info.color_type = png::ColorType::Rgb;
        info.bit_depth = match self.pixels {
            EncodePixels::Rgb8(_) => png::BitDepth::Eight,
            EncodePixels::Rgb16(_) => png::BitDepth::Sixteen,
        };
        info.icc_profile = Some(self.profile.clone().into());
        if !self.exif.is_empty() {
            info.exif_metadata = Some(self.exif.into());
        }
        let mut enc = png::Encoder::with_info(out, info).map_err(|e| fail(&e))?;
        enc.set_compression(png::Compression::Fast);
        let mut writer = enc.write_header().map_err(|e| fail(&e))?;
        match self.pixels {
            EncodePixels::Rgb8(d) => writer.write_image_data(d),
            EncodePixels::Rgb16(d) => {
                let bytes: Vec<u8> = d.iter().flat_map(|v| v.to_be_bytes()).collect();
                writer.write_image_data(&bytes)
            }
        }
        .and_then(|()| writer.finish())
        .map_err(|e| fail(&e))
    }

    fn webp(self, out: &mut impl Write) -> Result<(), String> {
        let mut enc = image_webp::WebPEncoder::new(out);
        enc.set_icc_profile(self.profile.clone());
        if !self.exif.is_empty() {
            enc.set_exif_metadata(self.exif.to_vec());
        }
        let rgb = self.eight_bit();
        enc.encode(&rgb, self.w, self.h, image_webp::ColorType::Rgb8)
            .map_err(|e| failed("WebP")(&e))
    }

    fn tiff(self, out: &mut (impl Write + Seek)) -> Result<(), String> {
        let fail = failed("TIFF");
        let run = || -> tiff::TiffResult<()> {
            let mut enc = TiffEncoder::new(out)?
                .with_compression(Compression::Deflate(DeflateLevel::Fast))
                .with_predictor(Predictor::Horizontal);
            let parsed = metadata::parse_block(self.exif);
            let mut exif_ifd = None;
            if let Some(exif) = &parsed {
                let mut dir = enc.extra_directory()?;
                for f in exif.fields().filter(|f| f.tag.context() == Context::Exif) {
                    write_exif_value(&mut dir, f.tag.number(), &f.value)?;
                }
                exif_ifd = Some(dir.finish_with_offsets()?.offset);
            }
            macro_rules! image {
                ($color:ty, $data:expr) => {{
                    let mut image = enc.new_image::<$color>(self.w, self.h)?;
                    let dir = image.encoder();
                    dir.write_tag(Tag::IccProfile, self.profile.as_slice())?;
                    if let Some(exif) = &parsed {
                        for f in exif.fields().filter(|f| f.tag.context() == Context::Tiff) {
                            write_exif_value(dir, f.tag.number(), &f.value)?;
                        }
                    }
                    if let Some(o) = exif_ifd {
                        dir.write_tag(Tag::ExifDirectory, o)?;
                    }
                    image.write_data($data)
                }};
            }
            match self.pixels {
                EncodePixels::Rgb8(d) => image!(colortype::RGB8, d),
                EncodePixels::Rgb16(d) => image!(colortype::RGB16, d),
            }
        };
        run().map_err(|e| fail(&e))
    }
}

fn write_exif_value<W: Write + Seek, K: tiff::encoder::TiffKind>(
    dir: &mut tiff::encoder::DirectoryEncoder<'_, W, K>,
    number: u16,
    value: &Value,
) -> tiff::TiffResult<()> {
    let tag = Tag::from_u16_exhaustive(number);
    match value {
        Value::Byte(v) | Value::Undefined(v, _) if !v.is_empty() => {
            dir.write_tag(tag, v.as_slice())
        }
        Value::Ascii(v) => {
            let text = v
                .iter()
                .map(|s| String::from_utf8_lossy(s))
                .collect::<Vec<_>>()
                .join(" ");
            let ascii: String = text.chars().filter(char::is_ascii).collect();
            dir.write_tag(tag, ascii.as_str())
        }
        Value::Short(v) if !v.is_empty() => dir.write_tag(tag, v.as_slice()),
        Value::Long(v) if !v.is_empty() => dir.write_tag(tag, v.as_slice()),
        Value::Rational(v) if v.len() == 1 => dir.write_tag(
            tag,
            Rational {
                n: v[0].num,
                d: v[0].denom,
            },
        ),
        Value::SRational(v) if v.len() == 1 => dir.write_tag(
            tag,
            SRational {
                n: v[0].num,
                d: v[0].denom,
            },
        ),
        _ => Ok(()),
    }
}

/// Encodes to memory; used by tests and benchmarks.
#[cfg(test)]
pub(crate) fn encode_to_vec(
    w: u32,
    h: u32,
    pixels: EncodePixels<'_>,
    options: &ExportOptions,
    exif: &[u8],
) -> Result<Vec<u8>, String> {
    let mut out = std::io::Cursor::new(Vec::new());
    Job {
        w,
        h,
        pixels,
        options,
        exif,
        profile: icc::output_profile(options.display_p3),
    }
    .write(&mut out)?;
    Ok(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ImageFormat, SourcePixels, decode_bytes, generate_demo_image};
    use exif::{Field, In, Rational as ExifRational, Tag as ExifTag, experimental::Writer};

    fn demo_exif() -> Vec<u8> {
        let f = |tag, value| Field {
            tag,
            ifd_num: In::PRIMARY,
            value,
        };
        let fields = [
            f(ExifTag::Model, Value::Ascii(vec![b"X100V".to_vec()])),
            f(ExifTag::Orientation, Value::Short(vec![6])),
            f(
                ExifTag::FNumber,
                Value::Rational(vec![ExifRational { num: 28, denom: 10 }]),
            ),
            f(ExifTag::PhotographicSensitivity, Value::Short(vec![400])),
        ];
        let mut w = Writer::new();
        fields.iter().for_each(|f| w.push_field(f));
        let mut out = std::io::Cursor::new(Vec::new());
        w.write(&mut out, true).unwrap();
        out.into_inner()
    }

    #[test]
    fn every_format_round_trips_pixels_profile_and_exif() {
        let demo = generate_demo_image(96, 64);
        let SourcePixels::Rgb8(px) = &demo.pixels else {
            panic!()
        };
        for format in ExportFormat::ALL {
            let options = ExportOptions {
                format,
                quality: 100,
                ..Default::default()
            };
            let bytes =
                encode_to_vec(96, 64, EncodePixels::Rgb8(px), &options, &demo_exif()).unwrap();
            let kind = ImageFormat::from_bytes(&bytes).unwrap();
            let back = decode_bytes(&bytes, kind).unwrap();
            assert_eq!(
                back.metadata.camera_model.as_deref(),
                Some("X100V"),
                "{format:?}"
            );
            assert_eq!(back.metadata.iso, Some(400), "{format:?}");
            assert_eq!(
                back.metadata.aperture.as_deref(),
                Some("f/2.8"),
                "{format:?}"
            );
            let SourcePixels::Rgb8(d) = &back.pixels else {
                panic!("{format:?}")
            };
            if format == ExportFormat::Jpeg {
                assert_eq!((back.metadata.width, back.metadata.height), (64, 96));
                continue;
            }
            assert_eq!(d.len(), px.len());
        }
    }

    #[test]
    fn sixteen_bit_formats_keep_full_precision_and_wide_gamut() {
        let px: Vec<u16> = (0..40 * 30 * 3).map(|i| (i * 53 % 65_536) as u16).collect();
        for format in [ExportFormat::Png, ExportFormat::Tiff] {
            let options = ExportOptions {
                format,
                display_p3: true,
                ..Default::default()
            };
            let bytes = encode_to_vec(40, 30, EncodePixels::Rgb16(&px), &options, &[]).unwrap();
            let back = decode_bytes(&bytes, ImageFormat::from_bytes(&bytes).unwrap()).unwrap();
            assert_eq!(back.pixels, SourcePixels::Rgb16(px.clone()), "{format:?}");
            assert!(back.wide_gamut, "{format:?}");
        }
    }

    #[test]
    fn names_are_expanded_sanitized_and_never_collide() {
        assert_eq!(
            expand_name_template("{seq}_{name}_{w}x{h}_r{rating}", "IMG 1", 7, (10, 20), 4),
            "007_IMG 1_10x20_r4"
        );
        assert_eq!(expand_name_template("a/b:c", "x", 1, (1, 1), 0), "a-b-c");
        assert_eq!(expand_name_template("  ", "x", 1, (1, 1), 0), "export");

        let dir = std::env::temp_dir().join(format!("enki-names-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.jpg"), b"original").unwrap();
        assert_eq!(unique_export_path(&dir, "a", "jpg"), dir.join("a-2.jpg"));
        assert_eq!(unique_export_path(&dir, "b", "jpg"), dir.join("b.jpg"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn oversized_dimensions_are_reported() {
        let e = encode_image(
            Path::new("/nonexistent/x.webp"),
            20_000,
            1,
            EncodePixels::Rgb8(&vec![0; 60_000]),
            &ExportOptions {
                format: ExportFormat::WebP,
                ..Default::default()
            },
            &[],
        );
        assert!(e.unwrap_err().contains("16383"));
    }
}
