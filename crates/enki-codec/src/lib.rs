//! Pure-Rust photo decoding (JPEG, PNG, WebP, TIFF, camera RAW), metadata, encoding, and storage.

pub mod config;
mod decode;
mod demo;
mod encode;
mod icc;
mod local_dto;
mod metadata;
mod raw;
pub mod recipe_io;
pub mod xmp;

use std::fs;
use std::path::{Path, PathBuf};

pub use decode::{
    decode_bytes, decode_image, decode_preview, decode_thumbnail, downsample_rgb8, shrink_rgb8,
};
pub use demo::generate_demo_image;
pub use encode::{
    EncodePixels, ExportFormat, ExportOptions, encode_image, encode_jpeg, expand_name_template,
    unique_export_path,
};

/// Why an unattended export refuses a photo with [`ImageMetadata::incomplete`] set.
pub const INCOMPLETE: &str = "The file is incomplete, so part of the photo is missing.";

/// Supported input container categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Jpeg,
    Png,
    WebP,
    Tiff,
    Raw,
}

/// File extensions Enki opens, grouped for file dialogs and folder scans.
pub const RAW_EXTENSIONS: [&str; 14] = [
    "dng", "cr2", "cr3", "nef", "nrw", "arw", "sr2", "raf", "orf", "rw2", "pef", "srw", "iiq",
    "3fr",
];

impl ImageFormat {
    /// Detect format from file extension (case-insensitive).
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "jpg" | "jpeg" | "jpe" | "jfif" => Some(Self::Jpeg),
            "png" => Some(Self::Png),
            "webp" => Some(Self::WebP),
            "tif" | "tiff" => Some(Self::Tiff),
            e if RAW_EXTENSIONS.contains(&e) => Some(Self::Raw),
            _ => None,
        }
    }

    /// Sniffs image container from leading magic bytes.
    ///
    /// TIFF magic is shared by most RAW formats, so RAW extensions must be checked first.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        match bytes {
            [0xFF, 0xD8, 0xFF, ..] => Some(Self::Jpeg),
            [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n', ..] => Some(Self::Png),
            [
                b'R',
                b'I',
                b'F',
                b'F',
                _,
                _,
                _,
                _,
                b'W',
                b'E',
                b'B',
                b'P',
                ..,
            ] => Some(Self::WebP),
            [b'I', b'I', 42 | 43, 0, ..] | [b'M', b'M', 0, 42 | 43, ..] => Some(Self::Tiff),
            _ => None,
        }
    }
}

/// Compact decoded source storage, packed RGB with an sRGB transfer curve.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourcePixels {
    Rgb8(Vec<u8>),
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
    /// The file ends early, so part of the photo is missing.
    pub incomplete: bool,
    /// Cleaned EXIF (TIFF structure) ready to embed in exports; empty when unavailable.
    pub exif: Vec<u8>,
}

impl ImageMetadata {
    /// Formats a concise one-line EXIF summary for Enki's top bar.
    pub fn summary_line(&self) -> String {
        let mut parts = vec![format!("{}×{}", self.width, self.height)];
        parts.extend(self.focal_length.clone());
        parts.extend(self.aperture.clone());
        parts.extend(self.shutter_speed.clone());
        parts.extend(self.iso.map(|iso| format!("ISO {iso}")));
        parts.join(" · ")
    }
}

/// Decoded source image ready for proxy generation and on-demand tile processing.
#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub format: ImageFormat,
    pub metadata: ImageMetadata,
    pub pixels: SourcePixels,
    /// Samples use Display P3 primaries instead of sRGB.
    pub wide_gamut: bool,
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
        .filter(|p| ImageFormat::from_path(p).is_some() && p.is_file())
        .collect();
    files.sort_by_cached_key(|p| {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        (name.to_lowercase(), p.clone())
    });
    files
}
