//! Heal (seamless membrane blend) and clone stamping baked into pixel stores.

use enki_core::color::linear_to_srgb;
use enki_core::local::HealSpot;

use crate::filter::Plane;
use crate::image::{LinearBuffer, SRGB_TO_P3, SourceData, SourceImage, SourceSpace, mat3};
use crate::mask::{stroke_bounds, stroke_coverage};

#[derive(Debug, Clone)]
enum Saved {
    Linear(Vec<[f32; 3]>),
    Rgb8(Vec<u8>),
    Rgb16(Vec<u16>),
}

/// Original pixels replaced by one heal, for exact restoration.
#[derive(Debug, Clone)]
pub struct Patch {
    rect: [usize; 4],
    saved: Saved,
}

fn copy_rows<T: Copy>(src: &[T], w: usize, n: usize, r: [usize; 4]) -> Vec<T> {
    (r[1]..r[3])
        .flat_map(|y| &src[(y * w + r[0]) * n..(y * w + r[2]) * n])
        .copied()
        .collect()
}

fn paste_rows<T: Copy>(dst: &mut [T], w: usize, n: usize, r: [usize; 4], saved: &[T]) {
    let len = (r[2] - r[0]) * n;
    for (y, row) in (r[1]..r[3]).zip(saved.chunks(len)) {
        dst[(y * w + r[0]) * n..][..len].copy_from_slice(row);
    }
}

impl Patch {
    pub fn write_linear(&self, img: &mut LinearBuffer) {
        if let Saved::Linear(s) = &self.saved {
            paste_rows(&mut img.pixels, img.width as usize, 1, self.rect, s);
        }
    }

    pub fn write_source(&self, img: &mut SourceImage) {
        let w = img.width as usize;
        match (&self.saved, &mut img.data) {
            (Saved::Rgb8(s), SourceData::Rgb8(d)) => paste_rows(d, w, 3, self.rect, s),
            (Saved::Rgb16(s), SourceData::Rgb16(d)) => paste_rows(d, w, 3, self.rect, s),
            _ => {}
        }
    }
}

/// Undoes patches newest-first so overlapping heals restore exactly.
pub fn restore(patches: &mut Vec<Patch>, mut write: impl FnMut(&Patch)) {
    while let Some(p) = patches.pop() {
        write(&p);
    }
}

struct Healed {
    rect: [usize; 4],
    pixels: Vec<[f32; 3]>,
    alpha: Vec<f32>,
}

fn heal(at: impl Fn(usize) -> [f32; 3], w: usize, h: usize, spot: &HealSpot) -> Option<Healed> {
    let scale = w.max(h) as f32;
    let radius = spot.radius.max(0.75 / scale);
    let margin = radius * 0.35 + 3.0 / scale;
    let rect = stroke_bounds(&spot.points, radius + margin, scale, w, h);
    let [x0, y0, x1, y1] = rect;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let (rw, rh) = (x1 - x0, y1 - y0);
    let cov = stroke_coverage(&spot.points, radius, spot.feather, scale, rect);
    let off = [
        (spot.offset[0] * scale).round() as i64,
        (spot.offset[1] * scale).round() as i64,
    ];
    let clamp = |v: i64, max: usize| v.clamp(0, max as i64 - 1) as usize;
    let src = |i: usize| {
        let x = clamp((x0 + i % rw) as i64 + off[0], w);
        let y = clamp((y0 + i / rw) as i64 + off[1], h);
        at(y * w + x)
    };
    let dst = |i: usize| at((y0 + i / rw) * w + x0 + i % rw);

    let n = rw * rh;
    let mut pixels: Vec<[f32; 3]> = (0..n).map(&src).collect();
    if !spot.clone_mode {
        let known: Vec<bool> = cov.data.iter().map(|&a| a <= 0.002).collect();
        if known.iter().any(|&k| k) {
            for c in 0..3 {
                let diff = Plane::from_fn(rw, rh, |i| {
                    if known[i] {
                        dst(i)[c] - pixels[i][c]
                    } else {
                        0.0
                    }
                });
                let fill = membrane(diff, &known);
                for (p, d) in pixels.iter_mut().zip(&fill.data) {
                    p[c] = (p[c] + d).max(0.0);
                }
            }
        }
    }
    let k = spot.opacity / 100.0;
    let alpha: Vec<f32> = cov.data.iter().map(|a| a * k).collect();
    for (i, p) in pixels.iter_mut().enumerate() {
        let d = dst(i);
        for c in 0..3 {
            p[c] = d[c] + (p[c] - d[c]) * alpha[i];
        }
    }
    Some(Healed {
        rect,
        pixels,
        alpha,
    })
}

/// Smoothly interpolates `v` into unknown cells: pull-push seed, then Laplace relaxation.
fn membrane(v: Plane, known: &[bool]) -> Plane {
    let weight = Plane::from_fn(v.w, v.h, |i| known[i] as u8 as f32);
    let mut out = pull_push(v, weight);
    let (w, h) = (out.w, out.h);
    if w > 2 && h > 2 {
        for it in 0..48 {
            for y in 1..h - 1 {
                for x in (1 + (y + it) % 2..w - 1).step_by(2) {
                    let i = y * w + x;
                    if !known[i] {
                        out.data[i] = 0.25
                            * (out.data[i - 1]
                                + out.data[i + 1]
                                + out.data[i - w]
                                + out.data[i + w]);
                    }
                }
            }
        }
    }
    out
}

fn pull_push(v: Plane, wt: Plane) -> Plane {
    let (w, h) = (v.w, v.h);
    if (w <= 2 && h <= 2) || wt.data.iter().all(|&k| k > 0.0) {
        let sum: f32 = wt.data.iter().sum();
        let mean = v.data.iter().zip(&wt.data).map(|(a, b)| a * b).sum::<f32>() / sum.max(1e-6);
        return v.zip(&wt, |a, k| if k > 0.0 { a } else { mean });
    }
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let mut cv = Plane::new(cw, ch);
    let mut ck = Plane::new(cw, ch);
    for y in 0..h {
        for x in 0..w {
            let (i, j) = (y * w + x, (y / 2) * cw + x / 2);
            cv.data[j] += v.data[i] * wt.data[i];
            ck.data[j] += wt.data[i];
        }
    }
    for (a, k) in cv.data.iter_mut().zip(&mut ck.data) {
        if *k > 0.0 {
            *a /= *k;
            *k = 1.0;
        }
    }
    let coarse = pull_push(cv, ck);
    let mut out = v;
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if wt.data[i] <= 0.0 {
                out.data[i] = coarse.sample((x as f32 - 0.5) * 0.5, (y as f32 - 0.5) * 0.5);
            }
        }
    }
    out
}

pub fn apply_linear(img: &mut LinearBuffer, spot: &HealSpot) -> Option<Patch> {
    let w = img.width as usize;
    let healed = heal(|i| img.pixels[i], w, img.height as usize, spot)?;
    let patch = Patch {
        rect: healed.rect,
        saved: Saved::Linear(copy_rows(&img.pixels, w, 1, healed.rect)),
    };
    paste_rows(&mut img.pixels, w, 1, healed.rect, &healed.pixels);
    Some(patch)
}

pub fn apply_source(img: &mut SourceImage, spot: &HealSpot) -> Option<Patch> {
    let w = img.width as usize;
    let healed = heal(|i| img.linear_at(i), w, img.height as usize, spot)?;
    let r = healed.rect;
    let encode = |p: [f32; 3]| {
        let p = match img.space {
            SourceSpace::Srgb => p,
            SourceSpace::DisplayP3 => mat3(&SRGB_TO_P3, p),
        };
        p.map(linear_to_srgb)
    };
    let encoded: Vec<[f32; 3]> = healed.pixels.iter().map(|&p| encode(p)).collect();
    let touched = |i: usize| healed.alpha[i / 3] > 0.0;
    let saved = match &mut img.data {
        SourceData::Rgb8(d) => {
            let saved = copy_rows(d, w, 3, r);
            let mut new = saved.clone();
            for (i, v) in new.iter_mut().enumerate().filter(|(i, _)| touched(*i)) {
                *v = (encoded[i / 3][i % 3] * 255.0).round() as u8;
            }
            paste_rows(d, w, 3, r, &new);
            Saved::Rgb8(saved)
        }
        SourceData::Rgb16(d) => {
            let saved = copy_rows(d, w, 3, r);
            let mut new = saved.clone();
            for (i, v) in new.iter_mut().enumerate().filter(|(i, _)| touched(*i)) {
                *v = (encoded[i / 3][i % 3] * 65_535.0).round() as u16;
            }
            paste_rows(d, w, 3, r, &new);
            Saved::Rgb16(saved)
        }
    };
    Some(Patch { rect: r, saved })
}

/// Picks the nearby patch whose surroundings best match `center`, as a source-space offset.
pub fn suggest_offset(img: &LinearBuffer, center: [f32; 2], radius: f32) -> [f32; 2] {
    let (w, h) = (img.width as f32, img.height as f32);
    let scale = w.max(h);
    let ring: Vec<[f32; 2]> = (0..24)
        .map(|i| {
            let a = i as f32 / 24.0 * std::f32::consts::TAU;
            [a.cos() * radius * 1.25, a.sin() * radius * 1.25]
        })
        .collect();
    let at = |p: [f32; 2]| {
        let x = (p[0] * scale).clamp(0.0, w - 1.0) as usize;
        let y = (p[1] * scale).clamp(0.0, h - 1.0) as usize;
        img.pixels[y * img.width as usize + x].map(|v| v.max(0.0).cbrt())
    };
    let inside = |p: [f32; 2]| {
        p[0] - radius > 0.0
            && p[1] - radius > 0.0
            && p[0] + radius < w / scale
            && p[1] + radius < h / scale
    };
    let target: Vec<[f32; 3]> = ring
        .iter()
        .map(|r| at([center[0] + r[0], center[1] + r[1]]))
        .collect();
    let mut best = ([radius * 2.4, 0.0], f32::MAX);
    for dist in [2.2_f32, 2.9, 3.8, 5.0] {
        for i in 0..16 {
            let a = i as f32 / 16.0 * std::f32::consts::TAU;
            let off = [a.cos() * radius * dist, a.sin() * radius * dist];
            let c = [center[0] + off[0], center[1] + off[1]];
            if !inside(c) {
                continue;
            }
            let mut cost = 0.0;
            let mid = at(c);
            for (r, t) in ring.iter().zip(&target) {
                let v = at([c[0] + r[0], c[1] + r[1]]);
                let inner = at([c[0] + r[0] * 0.5, c[1] + r[1] * 0.5]);
                for k in 0..3 {
                    cost += (v[k] - t[k]).powi(2) + 0.6 * (inner[k] - mid[k]).powi(2);
                }
            }
            cost *= 1.0 + dist * 0.03;
            if cost < best.1 {
                best = (off, cost);
            }
        }
    }
    best.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WorkingImage;

    fn gradient_with_blemish(w: usize, h: usize) -> WorkingImage {
        let mut rgb = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                let v = 60 + x * 120 / w;
                let hit = (x as i32 - 60).pow(2) + (y as i32 - 50).pow(2) < 25;
                let v = if hit { 5 } else { v as u8 };
                rgb.extend_from_slice(&[v, v, v]);
            }
        }
        WorkingImage::from_rgb8(w as u32, h as u32, rgb)
    }

    fn spot(clone_mode: bool) -> HealSpot {
        HealSpot {
            clone_mode,
            points: vec![[60.0 / 200.0, 50.0 / 200.0]],
            offset: [0.25, 0.1],
            radius: 9.0 / 200.0,
            feather: 0.0,
            opacity: 100.0,
        }
    }

    #[test]
    fn heal_blends_to_surroundings_while_clone_copies_and_undo_is_exact() {
        let original = gradient_with_blemish(200, 120);
        let mut img = original.clone();
        let i = 50 * 200 + 60;
        let expected = original.source.linear_at(50 * 200 + 75)[0]
            .min(original.source.linear_at(50 * 200 + 45)[0]);

        img.sync_heals(&[spot(false)], true);
        let healed = img.source.linear_at(i)[0];
        let near = original.source.linear_at(60 * 200 + 60)[0];
        assert!(
            (healed - near).abs() < 0.012,
            "{healed} vs {near}, {expected}"
        );
        assert!((img.proxy.pixels[i][0] - near).abs() < 0.012);

        img.sync_heals(&[spot(true)], true);
        let copied = img.source.linear_at(i)[0];
        let from = original.source.linear_at((50 + 20) * 200 + 60 + 50)[0];
        assert!((copied - from).abs() < 1e-4);

        img.sync_heals(&[], true);
        assert_eq!(img.source, original.source);
        assert_eq!(img.proxy, original.proxy);
    }

    #[test]
    fn suggested_source_avoids_the_blemish_and_stays_inside() {
        let img = gradient_with_blemish(200, 120);
        let c = [60.0 / 200.0, 50.0 / 200.0];
        let off = suggest_offset(&img.proxy, c, 0.045);
        assert!(off[0].hypot(off[1]) >= 0.09);
        assert!((0.045..0.955).contains(&(c[0] + off[0])));
        assert!((0.045..0.555).contains(&(c[1] + off[1])));
    }
}
