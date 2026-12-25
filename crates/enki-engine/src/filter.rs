//! Single-threaded spatial filters over `f32` planes.

/// Row-major scalar plane.
#[derive(Debug, Clone, Default)]
pub struct Plane {
    pub w: usize,
    pub h: usize,
    pub data: Vec<f32>,
}

impl Plane {
    pub fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            data: vec![0.0; w * h],
        }
    }

    pub fn from_fn(w: usize, h: usize, f: impl Fn(usize) -> f32) -> Self {
        Self {
            w,
            h,
            data: (0..w * h).map(f).collect(),
        }
    }

    pub fn zip(&self, o: &Self, f: impl Fn(f32, f32) -> f32) -> Self {
        Self {
            w: self.w,
            h: self.h,
            data: self
                .data
                .iter()
                .zip(&o.data)
                .map(|(&a, &b)| f(a, b))
                .collect(),
        }
    }

    /// Bilinear sample at pixel coordinates, clamped to the edge.
    #[inline(always)]
    pub fn sample(&self, x: f32, y: f32) -> f32 {
        let cx = x.clamp(0.0, (self.w - 1) as f32);
        let cy = y.clamp(0.0, (self.h - 1) as f32);
        let (x0, y0) = (cx as usize, cy as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (fx, fy) = (cx - x0 as f32, cy - y0 as f32);
        let (r0, r1) = (y0 * self.w, y1 * self.w);
        let top = self.data[r0 + x0] + (self.data[r0 + x1] - self.data[r0 + x0]) * fx;
        let bot = self.data[r1 + x0] + (self.data[r1 + x1] - self.data[r1 + x0]) * fx;
        top + (bot - top) * fy
    }
}

/// Edge-clamped box mean of radius `r`.
pub fn box_blur(src: &Plane, r: usize) -> Plane {
    if r == 0 {
        return src.clone();
    }
    let (w, h) = (src.w, src.h);
    let norm = 1.0 / (2 * r + 1) as f32;
    let mut tmp = vec![0.0_f32; w * h];
    for (out, row) in tmp.chunks_mut(w).zip(src.data.chunks(w)) {
        let mut sum = row[0] * (r + 1) as f32;
        for i in 1..=r {
            sum += row[i.min(w - 1)];
        }
        for (x, o) in out.iter_mut().enumerate() {
            *o = sum * norm;
            sum += row[(x + r + 1).min(w - 1)] - row[x.saturating_sub(r)];
        }
    }
    let mut data = vec![0.0_f32; w * h];
    let row = |y: usize| &tmp[y * w..(y + 1) * w];
    let mut sum: Vec<f32> = row(0).iter().map(|v| v * (r + 1) as f32).collect();
    for i in 1..=r {
        for (s, v) in sum.iter_mut().zip(row(i.min(h - 1))) {
            *s += v;
        }
    }
    for (y, out) in data.chunks_mut(w).enumerate() {
        let add = row((y + r + 1).min(h - 1));
        let sub = row(y.saturating_sub(r));
        for x in 0..w {
            out[x] = sum[x] * norm;
            sum[x] += add[x] - sub[x];
        }
    }
    Plane { w, h, data }
}

/// Separable Gaussian for small `sigma`.
pub fn gaussian(src: &Plane, sigma: f32) -> Plane {
    let r = (sigma * 2.8).ceil() as usize;
    if r == 0 || sigma < 0.05 {
        return src.clone();
    }
    let mut k: Vec<f32> = (0..=r)
        .map(|i| (-0.5 * (i as f32 / sigma).powi(2)).exp())
        .collect();
    let total = k[0] + 2.0 * k[1..].iter().sum::<f32>();
    k.iter_mut().for_each(|v| *v /= total);

    let (w, h) = (src.w, src.h);
    let mut tmp = vec![0.0_f32; w * h];
    let mut pad = vec![0.0_f32; w + 2 * r];
    for (out, row) in tmp.chunks_mut(w).zip(src.data.chunks(w)) {
        pad[..r].fill(row[0]);
        pad[r..r + w].copy_from_slice(row);
        pad[r + w..].fill(row[w - 1]);
        for (o, v) in out.iter_mut().zip(&pad[r..r + w]) {
            *o = v * k[0];
        }
        for (i, &ki) in k.iter().enumerate().skip(1) {
            for ((o, a), b) in out.iter_mut().zip(&pad[r - i..]).zip(&pad[r + i..]) {
                *o += (a + b) * ki;
            }
        }
    }
    let mut data = vec![0.0_f32; w * h];
    for (y, out) in data.chunks_mut(w).enumerate() {
        let row = |y: usize| &tmp[y * w..(y + 1) * w];
        for (o, v) in out.iter_mut().zip(row(y)) {
            *o = v * k[0];
        }
        for (i, &ki) in k.iter().enumerate().skip(1) {
            let a = row(y.saturating_sub(i));
            let b = row((y + i).min(h - 1));
            for ((o, a), b) in out.iter_mut().zip(a).zip(b) {
                *o += (a + b) * ki;
            }
        }
    }
    Plane { w, h, data }
}

/// Smoothed `(a, b)` such that `a · guide + b` is `src` guided-filtered by `guide`.
pub fn guided_ab(src: &Plane, guide: &Plane, r: usize, eps: f32) -> (Plane, Plane) {
    let mg = box_blur(guide, r);
    let ms = box_blur(src, r);
    let cgg = box_blur(&guide.zip(guide, |a, b| a * b), r);
    let cgs = box_blur(&guide.zip(src, |a, b| a * b), r);
    let mut a = Plane::new(src.w, src.h);
    let mut b = Plane::new(src.w, src.h);
    for i in 0..a.data.len() {
        let var = (cgg.data[i] - mg.data[i] * mg.data[i]).max(0.0);
        let cov = cgs.data[i] - mg.data[i] * ms.data[i];
        a.data[i] = cov / (var + eps);
        b.data[i] = ms.data[i] - a.data[i] * mg.data[i];
    }
    (box_blur(&a, r), box_blur(&b, r))
}

/// Guided filter of `src` steered by `guide`.
pub fn guided(src: &Plane, guide: &Plane, r: usize, eps: f32) -> Plane {
    let (mut out, b) = guided_ab(src, guide, r, eps);
    for i in 0..out.data.len() {
        out.data[i] = out.data[i] * guide.data[i] + b.data[i];
    }
    out
}

/// Separable edge-clamped minimum of radius `r`.
pub fn erode(src: &Plane, r: usize) -> Plane {
    let (w, h) = (src.w, src.h);
    let mut tmp = src.clone();
    for (out, row) in tmp.data.chunks_mut(w).zip(src.data.chunks(w)) {
        for (x, o) in out.iter_mut().enumerate() {
            let span = &row[x.saturating_sub(r)..(x + r + 1).min(w)];
            *o = span.iter().copied().fold(f32::INFINITY, f32::min);
        }
    }
    let mut out = tmp.clone();
    for y in 0..h {
        for k in y.saturating_sub(r)..(y + r + 1).min(h) {
            for x in 0..w {
                let v = tmp.data[k * w + x];
                let o = &mut out.data[y * w + x];
                *o = o.min(v);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blurs_preserve_constants_and_box_matches_direct_sum() {
        let flat = Plane::from_fn(33, 21, |_| 0.7);
        for p in [
            box_blur(&flat, 5),
            gaussian(&flat, 1.7),
            guided(&flat, &flat, 4, 0.01),
        ] {
            assert!(p.data.iter().all(|v| (v - 0.7).abs() < 1e-5));
        }
        let noise = Plane::from_fn(33, 21, |i| (i * 7919 % 101) as f32 / 101.0);
        let b = box_blur(&noise, 2);
        let mut want = 0.0;
        for y in 8..=12 {
            for x in 14..=18 {
                want += noise.data[y * 33 + x];
            }
        }
        assert!((b.data[10 * 33 + 16] - want / 25.0).abs() < 1e-5);
    }

    #[test]
    fn guided_filter_keeps_strong_edges_and_flattens_noise() {
        let (w, h) = (64, 32);
        let step = Plane::from_fn(w, h, |i| {
            let n = ((i * 7919 % 101) as f32 / 101.0 - 0.5) * 0.04;
            if i % w < 32 { n } else { 1.0 + n }
        });
        let out = guided(&step, &step, 4, 0.01);
        assert!(out.data[16 * w + 30] < 0.1 && out.data[16 * w + 33] > 0.9);
        let rough = |p: &Plane| {
            (4..26)
                .map(|x| (p.data[16 * w + x] - p.data[16 * w + x + 1]).abs())
                .sum::<f32>()
        };
        assert!(rough(&out) < rough(&step) * 0.4);
    }
}
