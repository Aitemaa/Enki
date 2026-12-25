//! ICC profile conversion into Enki's sRGB / Display P3 source stores.

use moxcms::{ColorProfile, DataColorSpace, Layout, TransformOptions};
use rayon::prelude::*;

use crate::SourcePixels;

const PROBES: [u16; 27] = [
    0, 0, 0, 65_535, 65_535, 65_535, 32_768, 32_768, 32_768, 65_535, 0, 0, 0, 65_535, 0, 0, 0,
    65_535, 52_000, 20_000, 9_000, 9_000, 40_000, 52_000, 12_000, 12_000, 12_000,
];

fn matches(src: &ColorProfile, dst: &ColorProfile) -> bool {
    let mut out = [0u16; 27];
    src.create_transform_16bit(Layout::Rgb, dst, Layout::Rgb, TransformOptions::default())
        .and_then(|t| t.transform(&PROBES, &mut out))
        .is_ok()
        && out.iter().zip(&PROBES).all(|(a, b)| a.abs_diff(*b) <= 400)
}

/// Returns pixels plus whether they now use Display P3 primaries.
///
/// Unreadable or non-RGB profiles are ignored and the samples treated as sRGB.
pub fn normalize(pixels: SourcePixels, icc: Option<&[u8]>) -> (SourcePixels, bool) {
    let Some(src) = icc.and_then(|b| ColorProfile::new_from_slice(b).ok()) else {
        return (pixels, false);
    };
    if src.color_space != DataColorSpace::Rgb || matches(&src, &ColorProfile::new_srgb()) {
        return (pixels, false);
    }
    let p3 = ColorProfile::new_display_p3();
    if matches(&src, &p3) {
        return (pixels, true);
    }
    let Ok(transform) =
        src.create_transform_16bit(Layout::Rgb, &p3, Layout::Rgb, TransformOptions::default())
    else {
        return (pixels, false);
    };
    let input: Vec<u16> = match pixels {
        SourcePixels::Rgb8(d) => d.iter().map(|&v| v as u16 * 257).collect(),
        SourcePixels::Rgb16(d) => d,
    };
    let mut out = vec![0u16; input.len()];
    const BLOCK: usize = 3 * 65_536;
    let ok = out
        .par_chunks_mut(BLOCK)
        .zip(input.par_chunks(BLOCK))
        .all(|(d, s)| transform.transform(s, d).is_ok());
    if ok {
        (SourcePixels::Rgb16(out), true)
    } else {
        (SourcePixels::Rgb16(input), false)
    }
}

/// D50-adapted primaries as `[red, green, blue]` XYZ columns.
const SRGB_XYZ: [[f64; 3]; 3] = [
    [0.43607, 0.22249, 0.01392],
    [0.38515, 0.71687, 0.09708],
    [0.14307, 0.06061, 0.71410],
];
const P3_XYZ: [[f64; 3]; 3] = [
    [0.51512, 0.24120, -0.00105],
    [0.29198, 0.69225, 0.04189],
    [0.15710, 0.06657, 0.78407],
];
const D50_XYZ: [f64; 3] = [0.9642, 1.0, 0.8249];
const D65_TO_D50: [f64; 9] = [
    1.04788, 0.02292, -0.05022, 0.02959, 0.99048, -0.01707, -0.00925, 0.01508, 0.75168,
];
/// `parametricCurveType` 3 parameters `g a b c d` of the sRGB transfer curve.
const SRGB_CURVE: [f64; 5] = [2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045];

fn fixed(values: &[f64]) -> impl Iterator<Item = u8> {
    values
        .iter()
        .flat_map(|v| ((v * 65_536.0).round() as i32).to_be_bytes())
}

fn numbers(kind: &[u8; 4], values: &[f64]) -> Vec<u8> {
    let mut tag = [&kind[..], &[0; 4]].concat();
    tag.extend(fixed(values));
    tag
}

fn text(value: &str) -> Vec<u8> {
    let mut tag = b"mluc\0\0\0\0\0\0\0\x01\0\0\0\x0cenUS".to_vec();
    tag.extend((value.len() as u32 * 2).to_be_bytes());
    tag.extend(28u32.to_be_bytes());
    tag.extend(value.encode_utf16().flat_map(u16::to_be_bytes));
    tag
}

/// ICC v4 display profile for an export.
pub fn output_profile(display_p3: bool) -> Vec<u8> {
    let (name, [red, green, blue]) = if display_p3 {
        ("Display P3", P3_XYZ)
    } else {
        ("sRGB", SRGB_XYZ)
    };
    let mut curve = b"para\0\0\0\0\0\x03\0\0".to_vec();
    curve.extend(fixed(&SRGB_CURVE));
    let blocks: [(&[&[u8; 4]], Vec<u8>); 8] = [
        (&[b"desc"], text(name)),
        (&[b"cprt"], text("Public domain")),
        (&[b"wtpt"], numbers(b"XYZ ", &D50_XYZ)),
        (&[b"chad"], numbers(b"sf32", &D65_TO_D50)),
        (&[b"rXYZ"], numbers(b"XYZ ", &red)),
        (&[b"gXYZ"], numbers(b"XYZ ", &green)),
        (&[b"bXYZ"], numbers(b"XYZ ", &blue)),
        (&[b"rTRC", b"gTRC", b"bTRC"], curve),
    ];
    let count: usize = blocks.iter().map(|(names, _)| names.len()).sum();
    let start = 128 + 4 + count * 12;
    let mut table = (count as u32).to_be_bytes().to_vec();
    let mut data = Vec::new();
    for (names, block) in &blocks {
        for name in *names {
            table.extend(*name);
            table.extend(((start + data.len()) as u32).to_be_bytes());
            table.extend((block.len() as u32).to_be_bytes());
        }
        data.extend(block);
        data.resize(data.len().next_multiple_of(4), 0);
    }

    let mut out = ((start + data.len()) as u32).to_be_bytes().to_vec();
    out.extend([0, 0, 0, 0, 4, 0x30, 0, 0]);
    out.extend(b"mntrRGB XYZ ");
    out.extend(
        [2026u16, 1, 1, 0, 0, 0]
            .iter()
            .flat_map(|v| v.to_be_bytes()),
    );
    out.extend(b"acsp");
    out.resize(68, 0);
    out.extend(fixed(&D50_XYZ));
    out.resize(128, 0);
    out.extend(table);
    out.extend(data);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_profiles_are_well_formed() {
        for p3 in [false, true] {
            let p = output_profile(p3);
            let word = |i: usize| u32::from_be_bytes(p[i..i + 4].try_into().unwrap());
            assert_eq!(word(0) as usize, p.len());
            assert_eq!([word(68), word(72), word(76)], [0xF6D6, 0x10000, 0xD32D]);
            for tag in 0..word(128) as usize {
                let (offset, size) = (word(136 + tag * 12), word(140 + tag * 12));
                assert_eq!(offset % 4, 0);
                assert!((offset + size) as usize <= p.len());
            }
        }
    }

    #[test]
    fn srgb_and_p3_pass_through_while_adobe_rgb_converts() {
        let px = SourcePixels::Rgb8(vec![200, 40, 30, 128, 128, 128]);
        let srgb = output_profile(false);
        assert_eq!(normalize(px.clone(), Some(&srgb)), (px.clone(), false));
        let p3 = output_profile(true);
        assert_eq!(normalize(px.clone(), Some(&p3)), (px.clone(), true));

        let adobe = ColorProfile::new_adobe_rgb().encode().unwrap();
        let (out, wide) = normalize(px, Some(&adobe));
        assert!(wide);
        let SourcePixels::Rgb16(d) = out else {
            panic!("expected 16-bit conversion")
        };
        assert!(d[0] > 200 * 257, "Adobe red is more saturated: {}", d[0]);
        assert!(d[3].abs_diff(d[4]) < 80 && d[4].abs_diff(d[5]) < 80);
        assert!(!normalize(SourcePixels::Rgb8(vec![1, 2, 3]), Some(b"junk")).1);
    }
}
