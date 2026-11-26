//! Pure-Rust image & camera RAW format definitions and compact source pixel storage.

use std::path::Path;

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
    pub iso: Option<u32>,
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
}
