//! Pure-Rust zero-dependency `.cube` 3D LUT parser, tetrahedral interpolator, and exporter.

use std::fmt;

/// Error returned when parsing or validating a `.cube` 3D LUT file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LutError {
    MissingSize,
    InvalidSize(usize),
    InvalidLine(usize),
    EntryCountMismatch { expected: usize, found: usize },
    InvalidDomain,
}

impl fmt::Display for LutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingSize => write!(f, "LUT missing LUT_3D_SIZE directive"),
            Self::InvalidSize(n) => write!(f, "invalid LUT_3D_SIZE {n} (expected 2..=65)"),
            Self::InvalidLine(line) => write!(f, "malformed LUT entry on line {line}"),
            Self::EntryCountMismatch { expected, found } => {
                write!(f, "LUT expected {expected} RGB entries, found {found}")
            }
            Self::InvalidDomain => write!(f, "invalid DOMAIN_MIN / DOMAIN_MAX bounds"),
        }
    }
}

impl std::error::Error for LutError {}

/// Standard Adobe/Resolve `.cube` 3D Look-Up Table stored in red-fastest (`R + size*(G + size*B)`) order.
#[derive(Debug, Clone, PartialEq)]
pub struct Lut3D {
    pub title: String,
    pub size: usize,
    pub domain_min: [f32; 3],
    pub domain_max: [f32; 3],
    pub data: Vec<[f32; 3]>,
}

impl Lut3D {
    /// Generates an identity 3D LUT of size `size` (typically 17 or 33).
    pub fn identity(title: impl Into<String>, size: usize) -> Self {
        let size = size.clamp(2, 65);
        let mut data = Vec::with_capacity(size * size * size);
        let denom = (size - 1) as f32;
        for b in 0..size {
            for g in 0..size {
                for r in 0..size {
                    data.push([r as f32 / denom, g as f32 / denom, b as f32 / denom]);
                }
            }
        }
        Self {
            title: title.into(),
            size,
            domain_min: [0.0, 0.0, 0.0],
            domain_max: [1.0, 1.0, 1.0],
            data,
        }
    }

    /// Generates a 3D LUT by evaluating a closure `f([r, g, b]) -> [r, g, b]` in sRGB `[0, 1]` space.
    pub fn from_fn(
        title: impl Into<String>,
        size: usize,
        mut f: impl FnMut([f32; 3]) -> [f32; 3],
    ) -> Self {
        let mut lut = Self::identity(title, size);
        for rgb in &mut lut.data {
            let out = f(*rgb);
            *rgb = [
                out[0].clamp(0.0, 1.0),
                out[1].clamp(0.0, 1.0),
                out[2].clamp(0.0, 1.0),
            ];
        }
        lut
    }

    /// Parses a standard `.cube` 3D LUT from text.
    pub fn parse_cube(input: &str) -> Result<Self, LutError> {
        let mut title = String::from("Untitled LUT");
        let mut size: Option<usize> = None;
        let mut domain_min = [0.0_f32; 3];
        let mut domain_max = [1.0_f32; 3];
        let mut data: Vec<[f32; 3]> = Vec::new();

        for (idx, raw_line) in input.lines().enumerate() {
            let line_no = idx + 1;
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }

            if let Some(rest) = line.strip_prefix("TITLE") {
                title = rest.trim().trim_matches('"').to_string();
                continue;
            }
            if let Some(rest) = line.strip_prefix("LUT_3D_SIZE") {
                let n: usize = rest
                    .trim()
                    .parse()
                    .map_err(|_| LutError::InvalidLine(line_no))?;
                if !(2..=65).contains(&n) {
                    return Err(LutError::InvalidSize(n));
                }
                size = Some(n);
                data.reserve(n * n * n);
                continue;
            }
            if let Some(rest) = line.strip_prefix("DOMAIN_MIN") {
                domain_min = parse_triple(rest, line_no)?;
                continue;
            }
            if let Some(rest) = line.strip_prefix("DOMAIN_MAX") {
                domain_max = parse_triple(rest, line_no)?;
                continue;
            }
            if line.starts_with("LUT_1D_SIZE")
                || line.starts_with("LUT_1D_INPUT_RANGE")
                || line.starts_with("LUT_3D_INPUT_RANGE")
            {
                continue;
            }

            data.push(parse_triple(line, line_no)?);
        }

        let size = size.ok_or(LutError::MissingSize)?;
        for c in 0..3 {
            if !domain_max[c].is_finite()
                || !domain_min[c].is_finite()
                || domain_max[c] <= domain_min[c]
            {
                return Err(LutError::InvalidDomain);
            }
        }
        let expected = size * size * size;
        if data.len() != expected {
            return Err(LutError::EntryCountMismatch {
                expected,
                found: data.len(),
            });
        }

        Ok(Self {
            title,
            size,
            domain_min,
            domain_max,
            data,
        })
    }

    /// Formats this LUT as a standard `.cube` text file compatible with Resolve/Lightroom/OBS.
    pub fn to_cube_string(&self) -> String {
        let mut out = String::with_capacity(self.data.len() * 28 + 128);
        out.push_str("# Exported by Enki Darkroom (K·A·R·E·L·I suite)\n");
        out.push_str(&format!("TITLE \"{}\"\n", self.title.replace('"', "'")));
        out.push_str(&format!("LUT_3D_SIZE {}\n", self.size));
        out.push_str(&format!(
            "DOMAIN_MIN {:.6} {:.6} {:.6}\n",
            self.domain_min[0], self.domain_min[1], self.domain_min[2]
        ));
        out.push_str(&format!(
            "DOMAIN_MAX {:.6} {:.6} {:.6}\n",
            self.domain_max[0], self.domain_max[1], self.domain_max[2]
        ));
        for &[r, g, b] in &self.data {
            out.push_str(&format!("{r:.6} {g:.6} {b:.6}\n"));
        }
        out
    }

    #[inline]
    fn at(&self, r: usize, g: usize, b: usize) -> [f32; 3] {
        let s = self.size;
        self.data[r + s * (g + s * b)]
    }

    /// Evaluates the 3D LUT using high-precision tetrahedral interpolation (zero banding).
    #[inline]
    pub fn sample_tetrahedral(&self, rgb: [f32; 3]) -> [f32; 3] {
        let max_idx = (self.size - 1) as f32;
        let rx = ((rgb[0] - self.domain_min[0]) / (self.domain_max[0] - self.domain_min[0]))
            .clamp(0.0, 1.0)
            * max_idx;
        let gx = ((rgb[1] - self.domain_min[1]) / (self.domain_max[1] - self.domain_min[1]))
            .clamp(0.0, 1.0)
            * max_idx;
        let bx = ((rgb[2] - self.domain_min[2]) / (self.domain_max[2] - self.domain_min[2]))
            .clamp(0.0, 1.0)
            * max_idx;

        let r0 = (rx.floor() as usize).min(self.size - 1);
        let g0 = (gx.floor() as usize).min(self.size - 1);
        let b0 = (bx.floor() as usize).min(self.size - 1);
        let r1 = (r0 + 1).min(self.size - 1);
        let g1 = (g0 + 1).min(self.size - 1);
        let b1 = (b0 + 1).min(self.size - 1);

        let dr = rx - r0 as f32;
        let dg = gx - g0 as f32;
        let db = bx - b0 as f32;

        let c000 = self.at(r0, g0, b0);
        let c111 = self.at(r1, g1, b1);

        // 6 tetrahedra partitioning the unit cube along the main diagonal (0,0,0)->(1,1,1).
        let (a, b, c) = if dr >= dg {
            if dg >= db {
                // dr >= dg >= db
                let c100 = self.at(r1, g0, b0);
                let c110 = self.at(r1, g1, b0);
                (sub3(c100, c000), sub3(c110, c100), sub3(c111, c110))
            } else if dr >= db {
                // dr >= db > dg
                let c100 = self.at(r1, g0, b0);
                let c101 = self.at(r1, g0, b1);
                return combine_tetra(
                    c000,
                    dr,
                    sub3(c100, c000),
                    db,
                    sub3(c101, c100),
                    dg,
                    sub3(c111, c101),
                );
            } else {
                // db > dr >= dg
                let c001 = self.at(r0, g0, b1);
                let c101 = self.at(r1, g0, b1);
                return combine_tetra(
                    c000,
                    db,
                    sub3(c001, c000),
                    dr,
                    sub3(c101, c001),
                    dg,
                    sub3(c111, c101),
                );
            }
        } else if db >= dg {
            // db >= dg > dr
            let c001 = self.at(r0, g0, b1);
            let c011 = self.at(r0, g1, b1);
            return combine_tetra(
                c000,
                db,
                sub3(c001, c000),
                dg,
                sub3(c011, c001),
                dr,
                sub3(c111, c011),
            );
        } else if db >= dr {
            // dg > db >= dr
            let c010 = self.at(r0, g1, b0);
            let c011 = self.at(r0, g1, b1);
            return combine_tetra(
                c000,
                dg,
                sub3(c010, c000),
                db,
                sub3(c011, c010),
                dr,
                sub3(c111, c011),
            );
        } else {
            // dg > dr > db
            let c010 = self.at(r0, g1, b0);
            let c110 = self.at(r1, g1, b0);
            return combine_tetra(
                c000,
                dg,
                sub3(c010, c000),
                dr,
                sub3(c110, c010),
                db,
                sub3(c111, c110),
            );
        };

        combine_tetra(c000, dr, a, dg, b, db, c)
    }

    /// Curated built-in procedural film LUTs shipped with Enki Darkroom (zero binary bloat).
    pub fn builtin(kind: BuiltinLut) -> Self {
        match kind {
            BuiltinLut::KodakWarm => Self::from_fn("Kodak Warm 2383", 17, |[r, g, b]| {
                // Filmic S-curve + warm golden highlights + slightly teal shadows.
                let s = |x: f32| {
                    let lifted = 0.02 + x * 0.96;
                    let c = lifted * lifted * (3.0 - 2.0 * lifted);
                    lifted * 0.55 + c * 0.45
                };
                let rr = s(r) * 1.05 + 0.015 * (1.0 - r);
                let gg = s(g) * 1.01;
                let bb = s(b) * 0.91 + 0.03 * (1.0 - b) * (1.0 - b);
                [rr, gg, bb]
            }),
            BuiltinLut::FujiCool => Self::from_fn("Fuji Crisp Cool", 17, |[r, g, b]| {
                let s = |x: f32| x * 0.72 + (x * x * (3.0 - 2.0 * x)) * 0.28;
                let rr = s(r) * 0.96;
                let gg = s(g) * 1.03 + 0.01 * (1.0 - g);
                let bb = s(b) * 1.06 + 0.02 * (1.0 - b);
                [rr, gg, bb]
            }),
            BuiltinLut::MatteCinema => Self::from_fn("Matte Cinema", 17, |[r, g, b]| {
                // Faded blacks + rolled highlights + teal-orange split.
                let fade = |x: f32| 0.055 + x * 0.89;
                let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                let rr = fade(r) + 0.045 * luma - 0.02 * (1.0 - luma);
                let gg = fade(g) + 0.005 * luma;
                let bb = fade(b) - 0.035 * luma + 0.04 * (1.0 - luma);
                [rr, gg, bb]
            }),
            BuiltinLut::NoirMono => Self::from_fn("Noir Silver Mono", 17, |[r, g, b]| {
                // High-contrast red-filtered silver gelatin monochrome.
                let y = (0.34 * r + 0.56 * g + 0.10 * b).clamp(0.0, 1.0);
                let c = y * y * (3.0 - 2.0 * y);
                let out = (y * 0.35 + c * 0.65).clamp(0.0, 1.0);
                [out, out * 0.99, out * 0.97]
            }),
        }
    }
}

/// Built-in procedural LUT profiles included in M1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinLut {
    KodakWarm,
    FujiCool,
    MatteCinema,
    NoirMono,
}

impl BuiltinLut {
    pub const ALL: [Self; 4] = [
        Self::KodakWarm,
        Self::FujiCool,
        Self::MatteCinema,
        Self::NoirMono,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::KodakWarm => "Kodak Warm",
            Self::FujiCool => "Fuji Cool",
            Self::MatteCinema => "Matte Cinema",
            Self::NoirMono => "Noir Mono",
        }
    }
}

#[inline]
fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
fn combine_tetra(
    base: [f32; 3],
    w1: f32,
    d1: [f32; 3],
    w2: f32,
    d2: [f32; 3],
    w3: f32,
    d3: [f32; 3],
) -> [f32; 3] {
    [
        base[0] + w1 * d1[0] + w2 * d2[0] + w3 * d3[0],
        base[1] + w1 * d1[1] + w2 * d2[1] + w3 * d3[1],
        base[2] + w1 * d1[2] + w2 * d2[2] + w3 * d3[2],
    ]
}

fn parse_triple(s: &str, line_no: usize) -> Result<[f32; 3], LutError> {
    let mut parts = s.split_whitespace();
    let r = parts
        .next()
        .and_then(|v| v.parse::<f32>().ok())
        .ok_or(LutError::InvalidLine(line_no))?;
    let g = parts
        .next()
        .and_then(|v| v.parse::<f32>().ok())
        .ok_or(LutError::InvalidLine(line_no))?;
    let b = parts
        .next()
        .and_then(|v| v.parse::<f32>().ok())
        .ok_or(LutError::InvalidLine(line_no))?;
    if !r.is_finite() || !g.is_finite() || !b.is_finite() {
        return Err(LutError::InvalidLine(line_no));
    }
    Ok([r, g, b])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_lut_round_trips_cube_text_and_samples_exact() {
        let lut = Lut3D::identity("Identity 9", 9);
        let text = lut.to_cube_string();
        let parsed = Lut3D::parse_cube(&text).expect("valid cube");
        assert_eq!(parsed.title, "Identity 9");
        assert_eq!(parsed.size, 9);

        let probes = [
            [0.0, 0.0, 0.0],
            [1.0, 1.0, 1.0],
            [0.13, 0.47, 0.89],
            [0.77, 0.21, 0.52],
            [0.33, 0.66, 0.11],
        ];
        for p in probes {
            let out = parsed.sample_tetrahedral(p);
            for c in 0..3 {
                assert!((out[c] - p[c]).abs() < 1e-5, "drift on {p:?}: {out:?}");
            }
        }
    }

    #[test]
    fn builtin_luts_stay_within_unit_cube() {
        for kind in BuiltinLut::ALL {
            let lut = Lut3D::builtin(kind);
            let out = lut.sample_tetrahedral([0.5, 0.4, 0.3]);
            for c in out {
                assert!((0.0..=1.0).contains(&c));
            }
        }
    }
}
