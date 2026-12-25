//! Mask alpha evaluation in source space.

use std::sync::{Arc, Mutex};

use enki_core::local::{BrushStroke, Mask, MaskOp, MaskShape};
use rayon::prelude::*;

use crate::filter::Plane;
use crate::math::{cbrt, luma, oklab, sat, smooth01};

const RASTER_EDGE: f32 = 1536.0;

type RasterKey = (Vec<BrushStroke>, [u32; 2]);

/// Recently rasterized brush coverage, keyed by stroke data.
#[derive(Debug, Default)]
pub struct RasterCache(Mutex<Vec<(RasterKey, Arc<Plane>)>>);

impl RasterCache {
    fn get(&self, strokes: &[BrushStroke], extent: [f32; 2]) -> Arc<Plane> {
        let size = extent.map(|e| ((e * RASTER_EDGE).round() as u32).max(1));
        let mut slots = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = slots
            .iter()
            .position(|((s, d), _)| *d == size && s == strokes)
        {
            let hit = slots.remove(i);
            let plane = hit.1.clone();
            slots.push(hit);
            return plane;
        }
        let plane = Arc::new(rasterize(strokes, size));
        if slots.len() >= 12 {
            slots.remove(0);
        }
        slots.push(((strokes.to_vec(), size), plane.clone()));
        plane
    }
}

/// Distance from `p` to segment `a–b`.
#[inline(always)]
fn seg_dist2(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let e = [p[0] - a[0], p[1] - a[1]];
    let len2 = d[0] * d[0] + d[1] * d[1];
    let t = sat((e[0] * d[0] + e[1] * d[1]) / crate::math::fmax(len2, 1e-12));
    let q = [e[0] - d[0] * t, e[1] - d[1] * t];
    q[0] * q[0] + q[1] * q[1]
}

/// Pixel bounds `[x0, y0, x1, y1)` of a stroke on a `w × h` grid of `scale` pixels per unit.
pub(crate) fn stroke_bounds(
    points: &[[f32; 2]],
    radius: f32,
    scale: f32,
    w: usize,
    h: usize,
) -> [usize; 4] {
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in points {
        for c in 0..2 {
            lo[c] = lo[c].min(p[c]);
            hi[c] = hi[c].max(p[c]);
        }
    }
    let px = |v: f32, max: usize| (v.max(0.0) as usize).min(max);
    [
        px(((lo[0] - radius) * scale).floor(), w),
        px(((lo[1] - radius) * scale).floor(), h),
        px(((hi[0] + radius) * scale).ceil() + 1.0, w),
        px(((hi[1] + radius) * scale).ceil() + 1.0, h),
    ]
}

/// Feathered coverage of a stroke inside `bounds`, row-major.
pub(crate) fn stroke_coverage(
    points: &[[f32; 2]],
    radius: f32,
    feather: f32,
    scale: f32,
    bounds: [usize; 4],
) -> Plane {
    let [x0, y0, x1, y1] = bounds;
    let (w, h) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
    let mut d2 = Plane::new(w, h);
    if w == 0 || h == 0 {
        return d2;
    }
    let single = [points[0], points[0]];
    let segs: Vec<&[[f32; 2]]> = if points.len() == 1 {
        vec![&single]
    } else {
        points.windows(2).collect()
    };
    let inner = radius * (1.0 - feather / 100.0);
    let inv = 1.0 / (radius - inner).max(0.75 / scale);
    d2.data.par_chunks_mut(w).enumerate().for_each(|(j, row)| {
        let y = (y0 + j) as f32 + 0.5;
        row.fill(f32::MAX);
        for s in &segs {
            let (a, b) = (s[0], s[1]);
            let (ymin, ymax) = (a[1].min(b[1]) - radius, a[1].max(b[1]) + radius);
            if y / scale < ymin || y / scale > ymax {
                continue;
            }
            let from = ((a[0].min(b[0]) - radius) * scale - x0 as f32).max(0.0) as usize;
            let to = ((a[0].max(b[0]) + radius) * scale - x0 as f32 + 2.0).max(0.0) as usize;
            let to = to.min(w);
            for (i, v) in row[from.min(to)..to].iter_mut().enumerate() {
                let x = (x0 + from + i) as f32 + 0.5;
                *v = crate::math::fmin(*v, seg_dist2([x / scale, y / scale], a, b));
            }
        }
        for v in row {
            *v = 1.0 - smooth01((v.sqrt() - inner) * inv);
        }
    });
    d2
}

fn rasterize(strokes: &[BrushStroke], size: [u32; 2]) -> Plane {
    let (w, h) = (size[0] as usize, size[1] as usize);
    let mut acc = Plane::new(w, h);
    for s in strokes {
        if s.points.is_empty() {
            continue;
        }
        let b = stroke_bounds(&s.points, s.radius, RASTER_EDGE, w, h);
        let cov = stroke_coverage(&s.points, s.radius, s.feather, RASTER_EDGE, b);
        let flow = s.flow / 100.0;
        for j in 0..cov.h {
            let row = &mut acc.data[(b[1] + j) * w + b[0]..][..cov.w];
            for (v, c) in row.iter_mut().zip(&cov.data[j * cov.w..]) {
                let k = c * flow;
                *v = if s.erase {
                    *v * (1.0 - k)
                } else {
                    1.0 - (1.0 - *v) * (1.0 - k)
                };
            }
        }
    }
    acc
}

enum Shape {
    Linear {
        from: [f32; 2],
        dir: [f32; 2],
    },
    Radial {
        center: [f32; 2],
        inv: [f32; 2],
        cos: f32,
        sin: f32,
        inner: f32,
        inv_feather: f32,
    },
    Brush(Arc<Plane>),
    Luma {
        lo: f32,
        hi: f32,
        inv: f32,
    },
    Color {
        lab: [f32; 3],
        inner: f32,
        inv: f32,
    },
}

/// Mask prepared for per-pixel evaluation.
pub struct PreparedMask {
    invert: bool,
    parts: Vec<(MaskOp, bool, Shape)>,
}

impl PreparedMask {
    pub fn new(mask: &Mask, extent: [f32; 2], cache: &RasterCache) -> Self {
        let parts = mask
            .components
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let shape = match &c.shape {
                    MaskShape::Linear { from, to } => {
                        let d = [to[0] - from[0], to[1] - from[1]];
                        let len2 = (d[0] * d[0] + d[1] * d[1]).max(1e-8);
                        Shape::Linear {
                            from: *from,
                            dir: [d[0] / len2, d[1] / len2],
                        }
                    }
                    MaskShape::Radial {
                        center,
                        radius,
                        angle_deg,
                        feather,
                    } => {
                        let a = angle_deg.to_radians();
                        let inner = 1.0 - feather / 100.0;
                        Shape::Radial {
                            center: *center,
                            inv: radius.map(|r| 1.0 / r.max(1e-4)),
                            cos: a.cos(),
                            sin: a.sin(),
                            inner,
                            inv_feather: 1.0 / (1.0 - inner).max(0.01),
                        }
                    }
                    MaskShape::Brush { strokes } => Shape::Brush(cache.get(strokes, extent)),
                    MaskShape::LumaRange { lo, hi, falloff } => Shape::Luma {
                        lo: lo / 100.0,
                        hi: hi / 100.0,
                        inv: 1.0 / (falloff / 100.0 * 0.5).max(0.005),
                    },
                    MaskShape::ColorRange { lab, range } => {
                        let outer = 0.02 + range / 100.0 * 0.24;
                        Shape::Color {
                            lab: *lab,
                            inner: outer * 0.45,
                            inv: 1.0 / (outer * 0.55),
                        }
                    }
                };
                (if i == 0 { MaskOp::Add } else { c.op }, c.invert, shape)
            })
            .collect();
        Self {
            invert: mask.invert,
            parts,
        }
    }

    /// Alpha at source point `p` whose pre-tone linear color is `rgb`.
    #[inline]
    pub fn alpha(&self, p: [f32; 2], rgb: [f32; 3]) -> f32 {
        let mut acc = 0.0;
        for (op, invert, shape) in &self.parts {
            let v = match shape {
                Shape::Linear { from, dir } => {
                    let t = (p[0] - from[0]) * dir[0] + (p[1] - from[1]) * dir[1];
                    1.0 - smooth01(t)
                }
                Shape::Radial {
                    center,
                    inv,
                    cos,
                    sin,
                    inner,
                    inv_feather,
                } => {
                    let d = [p[0] - center[0], p[1] - center[1]];
                    let x = (d[0] * cos + d[1] * sin) * inv[0];
                    let y = (d[1] * cos - d[0] * sin) * inv[1];
                    1.0 - smooth01(((x * x + y * y).sqrt() - inner) * inv_feather)
                }
                Shape::Brush(raster) => {
                    raster.sample(p[0] * RASTER_EDGE - 0.5, p[1] * RASTER_EDGE - 0.5)
                }
                Shape::Luma { lo, hi, inv } => {
                    let l = cbrt(luma(rgb[0], rgb[1], rgb[2]));
                    (1.0 - smooth01((lo - l) * inv)) * (1.0 - smooth01((l - hi) * inv))
                }
                Shape::Color { lab, inner, inv } => {
                    let c = oklab(rgb[0], rgb[1], rgb[2]);
                    let dl = (c[0] - lab[0]) * 0.4;
                    let (da, db) = (c[1] - lab[1], c[2] - lab[2]);
                    1.0 - smooth01(((dl * dl + da * da + db * db).sqrt() - inner) * inv)
                }
            };
            acc = op.combine(acc, if *invert { 1.0 - v } else { v });
        }
        if self.invert { 1.0 - acc } else { acc }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use enki_core::local::MaskComponent;

    fn eval(m: &Mask, p: [f32; 2], rgb: [f32; 3]) -> f32 {
        PreparedMask::new(m, [1.0, 0.75], &RasterCache::default()).alpha(p, rgb)
    }

    #[test]
    fn linear_and_radial_have_expected_extremes() {
        let lin = Mask::new(
            "l".into(),
            MaskShape::Linear {
                from: [0.5, 0.2],
                to: [0.5, 0.6],
            },
        );
        assert_eq!(eval(&lin, [0.1, 0.1], [0.5; 3]), 1.0);
        assert_eq!(eval(&lin, [0.9, 0.7], [0.5; 3]), 0.0);
        assert!((eval(&lin, [0.3, 0.4], [0.5; 3]) - 0.5).abs() < 1e-5);

        let rad = Mask::new(
            "r".into(),
            MaskShape::Radial {
                center: [0.5, 0.4],
                radius: [0.3, 0.1],
                angle_deg: 90.0,
                feather: 20.0,
            },
        );
        assert_eq!(eval(&rad, [0.5, 0.4], [0.5; 3]), 1.0);
        assert!(
            eval(&rad, [0.5, 0.6], [0.5; 3]) > 0.9,
            "long axis is vertical"
        );
        assert_eq!(eval(&rad, [0.65, 0.4], [0.5; 3]), 0.0);
    }

    #[test]
    fn brush_paints_erases_and_composes() {
        let stroke = |erase| BrushStroke {
            points: vec![[0.2, 0.3], [0.8, 0.3]],
            radius: 0.05,
            feather: 0.0,
            flow: 100.0,
            erase,
        };
        let mut m = Mask::new(
            "b".into(),
            MaskShape::Brush {
                strokes: vec![stroke(false)],
            },
        );
        assert!(eval(&m, [0.5, 0.3], [0.5; 3]) > 0.99);
        assert!(eval(&m, [0.5, 0.4], [0.5; 3]) < 0.01);
        m.components.push(MaskComponent {
            op: MaskOp::Subtract,
            invert: false,
            shape: MaskShape::LumaRange {
                lo: 90.0,
                hi: 100.0,
                falloff: 1.0,
            },
        });
        assert!(eval(&m, [0.5, 0.3], [1.0; 3]) < 0.01);
        assert!(eval(&m, [0.5, 0.3], [0.1; 3]) > 0.99);
        if let MaskShape::Brush { strokes } = &mut m.components[0].shape {
            strokes.push(stroke(true));
        }
        assert!(eval(&m, [0.5, 0.3], [0.1; 3]) < 0.01);
    }

    #[test]
    fn color_range_selects_only_similar_colors() {
        let red = [0.6, 0.05, 0.05];
        let m = Mask::new(
            "c".into(),
            MaskShape::ColorRange {
                lab: oklab(red[0], red[1], red[2]),
                range: 40.0,
            },
        );
        assert_eq!(eval(&m, [0.5, 0.5], red), 1.0);
        assert!(eval(&m, [0.5, 0.5], [0.05, 0.1, 0.6]) < 0.01);
    }
}
