//! Parametric and Fritsch-Carlson monotone cubic spline Tone Curves (zero overshoot).

use crate::local::finite_or;

/// Tone curve editing channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CurveChannel {
    #[default]
    Master,
    Red,
    Green,
    Blue,
}

impl CurveChannel {
    pub const ALL: [Self; 4] = [Self::Master, Self::Red, Self::Green, Self::Blue];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Master => "RGB",
            Self::Red => "R",
            Self::Green => "G",
            Self::Blue => "B",
        }
    }
}

/// A single control point on a normalized `[0.0, 1.0]` tone curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurvePoint {
    pub x: f32,
    pub y: f32,
}

impl CurvePoint {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// Parametric four-region tone curve (`-100.0..=100.0` per tonal band).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParametricCurve {
    pub highlights: f32,
    pub lights: f32,
    pub darks: f32,
    pub shadows: f32,
    /// Region divider positions along `[0.0, 1.0]` (default `[0.25, 0.50, 0.75]`).
    pub splits: [f32; 3],
}

impl Default for ParametricCurve {
    fn default() -> Self {
        Self {
            highlights: 0.0,
            lights: 0.0,
            darks: 0.0,
            shadows: 0.0,
            splits: [0.25, 0.50, 0.75],
        }
    }
}

impl ParametricCurve {
    pub fn is_identity(&self) -> bool {
        self.highlights.abs() < 1e-4
            && self.lights.abs() < 1e-4
            && self.darks.abs() < 1e-4
            && self.shadows.abs() < 1e-4
    }

    pub fn clamp_in_place(&mut self) {
        self.highlights = self.highlights.clamp(-100.0, 100.0);
        self.lights = self.lights.clamp(-100.0, 100.0);
        self.darks = self.darks.clamp(-100.0, 100.0);
        self.shadows = self.shadows.clamp(-100.0, 100.0);
        self.splits[0] = self.splits[0].clamp(0.10, 0.40);
        self.splits[1] = self.splits[1].clamp(self.splits[0] + 0.10, 0.75);
        self.splits[2] = self.splits[2].clamp(self.splits[1] + 0.10, 0.90);
    }

    /// Evaluates the parametric curve offset at normalized perceptual luminance `x in [0, 1]`.
    #[inline]
    pub fn eval(&self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        if self.is_identity() {
            return x;
        }
        let [s0, s1, s2] = self.splits;
        let w_sh = smooth_bell(x, 0.0, s0 * 0.55, s1);
        let w_dk = smooth_bell(x, 0.0, (s0 + s1) * 0.5, s2);
        let w_lt = smooth_bell(x, s0, (s1 + s2) * 0.5, 1.0);
        let w_hi = smooth_bell(x, s1, (s2 + 1.0) * 0.5, 1.0);

        let delta = (self.shadows / 100.0) * 0.16 * w_sh
            + (self.darks / 100.0) * 0.18 * w_dk
            + (self.lights / 100.0) * 0.18 * w_lt
            + (self.highlights / 100.0) * 0.16 * w_hi;

        // Pin black and white endpoints smoothly.
        let endpoint_pin = (4.0 * x * (1.0 - x)).powf(0.45);
        (x + delta * endpoint_pin).clamp(0.0, 1.0)
    }
}

/// Complete tone curve parameters (Parametric + Master/R/G/B Point Curves).
#[derive(Debug, Clone, PartialEq)]
pub struct ToneCurveParams {
    pub parametric: ParametricCurve,
    pub master: Vec<CurvePoint>,
    pub red: Vec<CurvePoint>,
    pub green: Vec<CurvePoint>,
    pub blue: Vec<CurvePoint>,
}

impl Default for ToneCurveParams {
    fn default() -> Self {
        Self {
            parametric: ParametricCurve::default(),
            master: default_curve_points(),
            red: default_curve_points(),
            green: default_curve_points(),
            blue: default_curve_points(),
        }
    }
}

/// Neutral linear identity curve endpoints `[(0,0), (1,1)]`.
pub fn default_curve_points() -> Vec<CurvePoint> {
    vec![CurvePoint::new(0.0, 0.0), CurvePoint::new(1.0, 1.0)]
}

/// Most control points one curve may hold.
pub const MAX_CURVE_POINTS: usize = 16;

/// Adds a control point (or lifts one already at that x) and returns its sorted index.
pub fn insert_point(pts: &mut Vec<CurvePoint>, x: f32, y: f32) -> usize {
    let (x, y) = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
    let nearest = pts
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1.x - x).abs().total_cmp(&(b.1.x - x).abs()))
        .map(|(i, p)| (i, (p.x - x).abs()));
    if let Some((i, d)) = nearest
        && (d < 0.025 || pts.len() >= MAX_CURVE_POINTS)
    {
        pts[i].y = y;
        return i;
    }
    let i = pts.partition_point(|p| p.x < x);
    pts.insert(i, CurvePoint::new(x, y));
    i
}

/// Moves control point `idx`, keeping x strictly ordered between neighbors.
pub fn move_point(pts: &mut [CurvePoint], idx: usize, x: f32, y: f32) {
    if idx >= pts.len() {
        return;
    }
    let lo = if idx == 0 {
        0.0
    } else {
        pts[idx - 1].x + 0.015
    };
    let hi = pts.get(idx + 1).map_or(1.0, |p| p.x - 0.015);
    pts[idx].x = x.clamp(lo.min(hi), hi.max(lo).min(1.0));
    pts[idx].y = y.clamp(0.0, 1.0);
}

/// Removes an interior control point, or resets an endpoint to its corner.
pub fn remove_point(pts: &mut Vec<CurvePoint>, idx: usize) {
    if idx >= pts.len() {
        return;
    }
    if idx == 0 {
        pts[0] = CurvePoint::new(0.0, 0.0);
    } else if idx + 1 == pts.len() {
        pts[idx] = CurvePoint::new(1.0, 1.0);
    } else {
        pts.remove(idx);
    }
}

impl ToneCurveParams {
    pub fn points(&self, ch: CurveChannel) -> &[CurvePoint] {
        match ch {
            CurveChannel::Master => &self.master,
            CurveChannel::Red => &self.red,
            CurveChannel::Green => &self.green,
            CurveChannel::Blue => &self.blue,
        }
    }

    pub fn points_mut(&mut self, ch: CurveChannel) -> &mut Vec<CurvePoint> {
        match ch {
            CurveChannel::Master => &mut self.master,
            CurveChannel::Red => &mut self.red,
            CurveChannel::Green => &mut self.green,
            CurveChannel::Blue => &mut self.blue,
        }
    }

    pub fn reset_channel(&mut self, ch: CurveChannel) {
        *self.points_mut(ch) = default_curve_points();
    }

    pub fn is_channel_identity(pts: &[CurvePoint]) -> bool {
        if pts.len() < 2 {
            return true;
        }
        pts.iter().all(|p| (p.y - p.x).abs() < 1e-4)
            && pts.first().is_none_or(|p| p.x <= 1e-4)
            && pts.last().is_none_or(|p| p.x >= 1.0 - 1e-4)
    }

    pub fn is_identity(&self) -> bool {
        self.parametric.is_identity()
            && Self::is_channel_identity(&self.master)
            && Self::is_channel_identity(&self.red)
            && Self::is_channel_identity(&self.green)
            && Self::is_channel_identity(&self.blue)
    }

    pub fn clamp_in_place(&mut self) {
        self.parametric.clamp_in_place();
        sanitize_points(&mut self.master);
        sanitize_points(&mut self.red);
        sanitize_points(&mut self.green);
        sanitize_points(&mut self.blue);
    }

    /// Inserts or moves a control point on `ch`, returning the sorted index of the point.
    pub fn insert_point(&mut self, ch: CurveChannel, x: f32, y: f32) -> usize {
        insert_point(self.points_mut(ch), x, y)
    }

    pub fn move_point(&mut self, ch: CurveChannel, idx: usize, x: f32, y: f32) {
        move_point(self.points_mut(ch), idx, x, y);
    }

    pub fn remove_point(&mut self, ch: CurveChannel, idx: usize) {
        remove_point(self.points_mut(ch), idx);
    }

    /// Evaluates a single channel's point curve via Fritsch-Carlson monotone cubic spline.
    pub fn eval_channel(&self, ch: CurveChannel, x: f32) -> f32 {
        eval_monotone_cubic(self.points(ch), x)
    }

    /// Bakes Parametric + Master + per-channel R/G/B curves into 3 fast 1024-entry perceptual LUTs.
    pub fn bake_rgb_luts(&self) -> [[f32; 1024]; 3] {
        let param_active = !self.parametric.is_identity();
        let master_spline = MonotoneSpline::new(&self.master);
        let red_spline = MonotoneSpline::new(&self.red);
        let green_spline = MonotoneSpline::new(&self.green);
        let blue_spline = MonotoneSpline::new(&self.blue);

        let mut r_lut = [0.0_f32; 1024];
        let mut g_lut = [0.0_f32; 1024];
        let mut b_lut = [0.0_f32; 1024];
        for i in 0..1024 {
            let x = i as f32 / 1023.0;
            let p = if param_active {
                self.parametric.eval(x)
            } else {
                x
            };
            let m = master_spline.eval(p);
            r_lut[i] = red_spline.eval(m);
            g_lut[i] = green_spline.eval(m);
            b_lut[i] = blue_spline.eval(m);
        }
        [r_lut, g_lut, b_lut]
    }
}

/// Precomputed Fritsch-Carlson monotone cubic Hermite spline (C¹ continuous, zero overshoot).
pub struct MonotoneSpline {
    xs: Vec<f32>,
    ys: Vec<f32>,
    ms: Vec<f32>,
}

impl MonotoneSpline {
    pub fn new(raw_points: &[CurvePoint]) -> Self {
        let mut pts = raw_points.to_vec();
        sanitize_points(&mut pts);
        let n = pts.len();
        let xs: Vec<f32> = pts.iter().map(|p| p.x).collect();
        let ys: Vec<f32> = pts.iter().map(|p| p.y).collect();

        if n < 2 {
            return Self {
                xs: vec![0.0, 1.0],
                ys: vec![0.0, 1.0],
                ms: vec![1.0, 1.0],
            };
        }

        let mut d = vec![0.0_f32; n - 1];
        for i in 0..(n - 1) {
            let dx = (xs[i + 1] - xs[i]).max(1e-5);
            d[i] = (ys[i + 1] - ys[i]) / dx;
        }

        let mut m = vec![0.0_f32; n];
        m[0] = d[0];
        m[n - 1] = d[n - 2];
        for i in 1..(n - 1) {
            if d[i - 1] * d[i] <= 0.0 {
                m[i] = 0.0;
            } else {
                // Weighted harmonic mean for smooth Fritsch-Carlson tangents.
                let h0 = xs[i] - xs[i - 1];
                let h1 = xs[i + 1] - xs[i];
                let w1 = 2.0 * h1 + h0;
                let w2 = h1 + 2.0 * h0;
                m[i] = (w1 + w2) / (w1 / d[i - 1] + w2 / d[i]);
            }
        }

        // Enforce monotonicity constraint (Fritsch-Carlson alpha^2 + beta^2 <= 9).
        for i in 0..(n - 1) {
            if d[i].abs() < 1e-6 {
                m[i] = 0.0;
                m[i + 1] = 0.0;
            } else {
                let a = m[i] / d[i];
                let b = m[i + 1] / d[i];
                let sq = a * a + b * b;
                if sq > 9.0 {
                    let tau = 3.0 / sq.sqrt();
                    m[i] = tau * a * d[i];
                    m[i + 1] = tau * b * d[i];
                }
            }
        }

        Self { xs, ys, ms: m }
    }

    #[inline]
    pub fn eval(&self, x: f32) -> f32 {
        let n = self.xs.len();
        if x <= self.xs[0] {
            return self.ys[0].clamp(0.0, 1.0);
        }
        if x >= self.xs[n - 1] {
            return self.ys[n - 1].clamp(0.0, 1.0);
        }
        let mut lo = 0usize;
        let mut hi = n - 1;
        while lo + 1 < hi {
            let mid = (lo + hi) / 2;
            if self.xs[mid] <= x {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let h = (self.xs[lo + 1] - self.xs[lo]).max(1e-5);
        let t = ((x - self.xs[lo]) / h).clamp(0.0, 1.0);
        let t2 = t * t;
        let t3 = t2 * t;
        let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
        let h10 = t3 - 2.0 * t2 + t;
        let h01 = -2.0 * t3 + 3.0 * t2;
        let h11 = t3 - t2;
        let y = h00 * self.ys[lo]
            + h10 * h * self.ms[lo]
            + h01 * self.ys[lo + 1]
            + h11 * h * self.ms[lo + 1];
        y.clamp(0.0, 1.0)
    }
}

/// Convenience one-shot evaluator for a point curve.
pub fn eval_monotone_cubic(points: &[CurvePoint], x: f32) -> f32 {
    MonotoneSpline::new(points).eval(x)
}

pub(crate) fn sanitize_points(pts: &mut Vec<CurvePoint>) {
    if pts.len() < 2 {
        *pts = default_curve_points();
        return;
    }
    for p in pts.iter_mut() {
        p.x = finite_or(p.x, 0.5).clamp(0.0, 1.0);
        p.y = finite_or(p.y, 0.5).clamp(0.0, 1.0);
    }
    pts.sort_by(|a, b| a.x.total_cmp(&b.x));
    pts.dedup_by(|b, a| b.x - a.x < 1e-4);
    if pts.len() < 2 {
        *pts = default_curve_points();
    }
}

#[inline]
fn smooth_bell(x: f32, left: f32, center: f32, right: f32) -> f32 {
    if x <= left || x >= right {
        return 0.0;
    }
    let t = if x < center {
        (x - left) / (center - left).max(1e-4)
    } else {
        (right - x) / (right - center).max(1e-4)
    };
    let s = t.clamp(0.0, 1.0);
    s * s * (3.0 - 2.0 * s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_curve_bakes_to_exact_ramp() {
        let curve = ToneCurveParams::default();
        assert!(curve.is_identity());
        let luts = curve.bake_rgb_luts();
        for i in [0, 127, 512, 800, 1023] {
            let expected = i as f32 / 1023.0;
            for ch in luts {
                assert!((ch[i] - expected).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn monotone_cubic_spline_never_overshoots_flat_step() {
        let pts = vec![
            CurvePoint::new(0.0, 0.1),
            CurvePoint::new(0.3, 0.1),
            CurvePoint::new(0.7, 0.9),
            CurvePoint::new(1.0, 0.9),
        ];
        let spline = MonotoneSpline::new(&pts);
        for i in 0..=100 {
            let x = i as f32 / 100.0;
            let y = spline.eval(x);
            assert!(
                (0.1 - 1e-4..=0.9 + 1e-4).contains(&y),
                "overshoot at x={x}: y={y}"
            );
        }
    }

    #[test]
    fn s_curve_darkens_shadows_and_lifts_highlights() {
        let mut curve = ToneCurveParams::default();
        curve.insert_point(CurveChannel::Master, 0.25, 0.18);
        curve.insert_point(CurveChannel::Master, 0.75, 0.84);
        let luts = curve.bake_rgb_luts();
        assert!(luts[0][256] < 0.22);
        assert!(luts[0][768] > 0.80);
    }

    #[test]
    fn parametric_highlights_and_shadows_adjust_independent_bands() {
        let mut curve = ToneCurveParams::default();
        curve.parametric.shadows = 50.0;
        curve.parametric.highlights = -50.0;
        assert!(curve.parametric.eval(0.15) > 0.15);
        assert!(curve.parametric.eval(0.85) < 0.85);
        assert!((curve.parametric.eval(0.0)).abs() < 1e-5);
        assert!((curve.parametric.eval(1.0) - 1.0).abs() < 1e-5);
    }
}
