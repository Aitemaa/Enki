//! EXIF reading, summarizing, and re-encoding for exports.

use std::io::Cursor;

use exif::experimental::Writer;
use exif::{Context, Exif, Field, In, Tag, Value};

use crate::ImageMetadata;

/// Reads EXIF from any container the parser understands; missing data leaves defaults.
pub fn read(bytes: &[u8]) -> ImageMetadata {
    let mut meta = ImageMetadata {
        orientation: 1,
        ..Default::default()
    };
    let Ok(exif) = exif::Reader::new().read_from_container(&mut Cursor::new(bytes)) else {
        return meta;
    };
    let get = |tag| exif.get_field(tag, In::PRIMARY);
    let text = |tag| {
        get(tag)
            .map(|f| {
                let s = f.display_value().to_string();
                s.trim_matches('"').trim().to_string()
            })
            .filter(|s| !s.is_empty())
    };
    if let Some(v) = get(Tag::Orientation).and_then(|f| f.value.get_uint(0)) {
        meta.orientation = v as u16;
    }
    meta.camera_model = text(Tag::Model);
    meta.lens_model = text(Tag::LensModel);
    meta.focal_length = text(Tag::FocalLength).map(|v| format!("{v}mm"));
    meta.aperture = text(Tag::FNumber).map(|v| format!("f/{v}"));
    meta.shutter_speed = text(Tag::ExposureTime).map(|v| format!("{v}s"));
    meta.iso = get(Tag::PhotographicSensitivity).and_then(|f| f.value.get_uint(0));
    meta.exif = reencode(&exif).unwrap_or_default();
    meta
}

fn keep(f: &Field) -> bool {
    if f.ifd_num != In::PRIMARY || matches!(f.value, Value::Unknown(..)) {
        return false;
    }
    match f.tag.context() {
        Context::Tiff => [
            Tag::Make,
            Tag::Model,
            Tag::DateTime,
            Tag::Artist,
            Tag::Copyright,
            Tag::ImageDescription,
        ]
        .contains(&f.tag),
        Context::Exif => ![
            Tag::MakerNote,
            Tag::PixelXDimension,
            Tag::PixelYDimension,
            Tag::ColorSpace,
            Tag::InteroperabilityIndex,
            Tag::InteroperabilityVersion,
        ]
        .contains(&f.tag),
        Context::Gps => true,
        _ => false,
    }
}

fn reencode(exif: &Exif) -> Option<Vec<u8>> {
    let field = |tag, value| Field {
        tag,
        ifd_num: In::PRIMARY,
        value,
    };
    let extra = [
        field(Tag::Orientation, Value::Short(vec![1])),
        field(
            Tag::Software,
            Value::Ascii(vec![enki_core::APP_NAME.as_bytes().to_vec()]),
        ),
    ];
    let mut writer = Writer::new();
    for f in exif.fields().filter(|f| keep(f)).chain(&extra) {
        writer.push_field(f);
    }
    let mut out = Cursor::new(Vec::new());
    writer.write(&mut out, true).ok()?;
    Some(out.into_inner())
}

/// Parsed fields of an embeddable EXIF block.
pub fn parse_block(block: &[u8]) -> Option<Exif> {
    exif::Reader::new().read_raw(block.to_vec()).ok()
}

/// Applies an EXIF orientation to packed RGB samples.
pub fn orient<T: Copy + Default>(
    w: u32,
    h: u32,
    src: Vec<T>,
    orientation: u16,
) -> (u32, u32, Vec<T>) {
    if !(2..=8).contains(&orientation) {
        return (w, h, src);
    }
    let (uw, uh) = (w as usize, h as usize);
    let (nw, nh) = if orientation >= 5 { (uh, uw) } else { (uw, uh) };
    let mut out = vec![T::default(); src.len()];
    for (y, row) in out.chunks_mut(nw * 3).enumerate().take(nh) {
        for (x, px) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let (sx, sy) = match orientation {
                2 => (uw - 1 - x, y),
                3 => (uw - 1 - x, uh - 1 - y),
                4 => (x, uh - 1 - y),
                5 => (y, x),
                6 => (y, uh - 1 - x),
                7 => (uw - 1 - y, uh - 1 - x),
                _ => (uw - 1 - y, x),
            };
            let o = (sy * uw + sx) * 3;
            px.copy_from_slice(&src[o..o + 3]);
        }
    }
    (nw as u32, nh as u32, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orientation_matches_the_exif_definition() {
        let src: Vec<u8> = (0..6).flat_map(|i| [i; 3]).collect();
        let grid = |o| {
            let (w, h, d) = orient(3, 2, src.clone(), o);
            (w, h, d.iter().step_by(3).copied().collect::<Vec<u8>>())
        };
        assert_eq!(grid(1), (3, 2, vec![0, 1, 2, 3, 4, 5]));
        assert_eq!(grid(2), (3, 2, vec![2, 1, 0, 5, 4, 3]));
        assert_eq!(grid(3), (3, 2, vec![5, 4, 3, 2, 1, 0]));
        assert_eq!(grid(4), (3, 2, vec![3, 4, 5, 0, 1, 2]));
        assert_eq!(grid(5), (2, 3, vec![0, 3, 1, 4, 2, 5]));
        assert_eq!(grid(6), (2, 3, vec![3, 0, 4, 1, 5, 2]));
        assert_eq!(grid(7), (2, 3, vec![5, 2, 4, 1, 3, 0]));
        assert_eq!(grid(8), (2, 3, vec![2, 5, 1, 4, 0, 3]));
    }
}
