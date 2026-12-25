//! Whole-photo spatial analysis in source space, computed once and shared by preview and export.

use crate::filter::{Plane, erode, guided_ab};
use crate::image::LinearBuffer;
use crate::math::{log2, luma};

/// Edge-aware luminance bases, haze density, and airlight.
///
/// Every texel packs `(a, b)` pairs evaluated as `a · log2 luminance + b`.
#[derive(Debug, Clone)]
pub struct Analysis {
    grid: Vec<[f32; 8]>,
    w: usize,
    h: usize,
    pub airlight: [f32; 3],
    long: f32,
}

#[inline(always)]
pub fn log_luma(p: [f32; 3]) -> f32 {
    log2(crate::math::fmax(luma(p[0], p[1], p[2]), 0.0) + 1.0 / 1024.0)
}

impl Analysis {
    pub fn new(img: &LinearBuffer) -> Self {
        let (w, h) = (img.width as usize, img.height as usize);
        let long = w.max(h) as f32;
        let radius = |frac: f32| ((long * frac).round() as usize).max(1);
        let l = Plane::from_fn(w, h, |i| log_luma(img.pixels[i]));
        let own = |r: usize, eps: f32| guided_ab(&l, &l, r, eps);
        let ((region, clarity), (texture, (haze, airlight))) = rayon::join(
            || rayon::join(|| own(radius(0.020), 0.30), || own(radius(0.016), 0.90)),
            || {
                rayon::join(
                    || own(radius(0.0035), 0.10),
                    || haze_coeffs(img, &l, radius(0.006), radius(0.024)),
                )
            },
        );
        let grid = (0..w * h)
            .map(|i| {
                [
                    region.0.data[i],
                    clarity.0.data[i],
                    texture.0.data[i],
                    haze.0.data[i],
                    region.1.data[i],
                    clarity.1.data[i],
                    texture.1.data[i],
                    haze.1.data[i],
                ]
            })
            .collect();
        Self {
            grid,
            w,
            h,
            airlight,
            long,
        }
    }

    /// `[region, clarity, texture]` residuals and haze density at source point `p`.
    #[inline(always)]
    pub fn maps(&self, p: [f32; 2], l: f32) -> [f32; 4] {
        let cx = (p[0] * self.long - 0.5).clamp(0.0, (self.w - 1) as f32);
        let cy = (p[1] * self.long - 0.5).clamp(0.0, (self.h - 1) as f32);
        let (x0, y0) = (cx as usize, cy as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (fx, fy) = (cx - x0 as f32, cy - y0 as f32);
        let q = [
            &self.grid[y0 * self.w + x0],
            &self.grid[y0 * self.w + x1],
            &self.grid[y1 * self.w + x0],
            &self.grid[y1 * self.w + x1],
        ];
        let k = [
            (1.0 - fx) * (1.0 - fy),
            fx * (1.0 - fy),
            (1.0 - fx) * fy,
            fx * fy,
        ];
        let c: [f32; 8] = std::array::from_fn(|i| {
            q[0][i] * k[0] + q[1][i] * k[1] + q[2][i] * k[2] + q[3][i] * k[3]
        });
        [
            l - (c[0] * l + c[4]),
            l - (c[1] * l + c[5]),
            l - (c[2] * l + c[6]),
            (c[3] * l + c[7]).clamp(0.0, 1.0),
        ]
    }
}

fn haze_coeffs(
    img: &LinearBuffer,
    l: &Plane,
    patch: usize,
    r: usize,
) -> ((Plane, Plane), [f32; 3]) {
    let (w, h) = (l.w, l.h);
    let min_rgb = Plane::from_fn(w, h, |i| {
        let p = img.pixels[i];
        p[0].min(p[1]).min(p[2]).clamp(0.0, 1.0)
    });
    let dark = erode(&min_rgb, patch);
    let mut order: Vec<u32> = (0..dark.data.len() as u32).collect();
    let top = (order.len() / 1000).max(1);
    order.select_nth_unstable_by(top - 1, |&a, &b| {
        dark.data[b as usize].total_cmp(&dark.data[a as usize])
    });
    let mut air = [0.0_f32; 3];
    for &i in &order[..top] {
        for (a, v) in air.iter_mut().zip(img.pixels[i as usize]) {
            *a += v.clamp(0.0, 1.0) / top as f32;
        }
    }
    let gray = (air[0] + air[1] + air[2]) / 3.0;
    let air = air.map(|v| (0.5 * (v + gray)).clamp(0.30, 1.0));
    let veil = Plane::from_fn(w, h, |i| {
        let p = img.pixels[i];
        (p[0] / air[0])
            .min(p[1] / air[1])
            .min(p[2] / air[2])
            .clamp(0.0, 1.0)
    });
    let (a, b) = guided_ab(&erode(&veil, patch), l, r, 0.05);
    ((a, b), air)
}
