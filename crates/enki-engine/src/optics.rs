//! Lateral chromatic aberration estimation.

use crate::image::{Level, SourceImage};

/// Best `(ca_red, ca_blue)` slider values aligning red and blue detail to green.
pub fn estimate_ca(src: &SourceImage) -> (f32, f32) {
    let level = Level::Source(src);
    let (w, h) = (src.width as f32, src.height as f32);
    let (cx, cy) = (w * 0.5, h * 0.5);
    let corner = cx.hypot(cy);
    let log = |v: f32| (v.max(0.0) + 0.004).ln();
    let at = |x: f32, y: f32| level.sample(x, y).unwrap_or([0.0; 3]).map(log);

    const HALF: i32 = 6;
    let mut edges: Vec<(f32, [f32; 2])> = Vec::new();
    for a in 0..360 {
        let (dy, dx) = (a as f32).to_radians().sin_cos();
        let mut best = (0.0_f32, [0.0_f32; 2]);
        for s in 0..64 {
            let r = corner * (0.45 + 0.5 * s as f32 / 64.0);
            let p = [cx + dx * r, cy + dy * r];
            if p[0] < 12.0 || p[1] < 12.0 || p[0] > w - 13.0 || p[1] > h - 13.0 {
                continue;
            }
            let g = (at(p[0] + dx * 2.0, p[1] + dy * 2.0)[1]
                - at(p[0] - dx * 2.0, p[1] - dy * 2.0)[1])
                .abs();
            if g > best.0 {
                best = (g, p);
            }
        }
        if best.0 > 0.15 {
            edges.push(best);
        }
    }
    if edges.len() < 24 {
        return (0.0, 0.0);
    }

    let cost = |ch: usize, slider: f32| {
        let k = slider / 100.0 * 0.003;
        let mut total = 0.0;
        for (_, p) in &edges {
            let (rx, ry) = (p[0] - cx, p[1] - cy);
            let len = rx.hypot(ry).max(1.0);
            let (dx, dy) = (rx / len, ry / len);
            let mut g = [0.0_f32; (2 * HALF + 1) as usize];
            let mut c = g;
            for i in -HALF..=HALF {
                let t = i as f32;
                g[(i + HALF) as usize] = at(p[0] + dx * t, p[1] + dy * t)[1];
                let (x, y) = (rx + dx * t, ry + dy * t);
                c[(i + HALF) as usize] = at(cx + x * (1.0 + k), cy + y * (1.0 + k))[ch];
            }
            total += 1.0 - correlation(&g, &c);
        }
        total
    };
    let solve = |ch: usize| {
        let search = |from: f32, step: f32, n: i32| {
            (-n..=n)
                .map(|i| from + i as f32 * step)
                .filter(|v| v.abs() <= 100.0)
                .map(|v| (cost(ch, v), v))
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map_or(0.0, |b| b.1)
        };
        let coarse = search(0.0, 10.0, 10);
        let fine = search(coarse, 1.0, 9);
        if cost(ch, fine) < cost(ch, 0.0) * 0.97 {
            fine
        } else {
            0.0
        }
    };
    rayon::join(|| solve(0), || solve(2))
}

fn correlation(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len() as f32;
    let (ma, mb) = (a.iter().sum::<f32>() / n, b.iter().sum::<f32>() / n);
    let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        ab += (x - ma) * (y - mb);
        aa += (x - ma) * (x - ma);
        bb += (y - mb) * (y - mb);
    }
    if aa * bb < 1e-9 {
        return 0.0;
    }
    ab / (aa * bb).sqrt()
}
