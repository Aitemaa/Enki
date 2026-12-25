//! Output → source coordinate mapping for crop, straighten, perspective, flips, and lens geometry.

use enki_core::local::OpticsParams;
use enki_core::recipe::GeometryParams;

/// Computes cropped + rotated output pixel dimensions.
pub fn geometry_output_dims(src_w: u32, src_h: u32, geom: &GeometryParams) -> (u32, u32) {
    let (rot_w, rot_h) = if geom.rotate_90 % 2 == 1 {
        (src_h, src_w)
    } else {
        (src_w, src_h)
    };
    let crop = geom.crop.clamped();
    (
        ((rot_w as f32 * crop.w).round() as u32).max(1),
        ((rot_h as f32 * crop.h).round() as u32).max(1),
    )
}

/// Maps normalized output coordinates to source space (upright source pixels ÷ long edge).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewMap {
    crop: [f32; 4],
    /// Rotated frame size in long-edge units.
    frame: [f32; 2],
    /// Source size in long-edge units.
    src: [f32; 2],
    rotate_90: u8,
    flip_h: bool,
    flip_v: bool,
    cos_a: f32,
    sin_a: f32,
    stretch: [f32; 2],
    persp: [f32; 2],
    offset: [f32; 2],
    scale: f32,
    distort: f32,
    warped: bool,
}

impl ViewMap {
    pub fn new(src_w: u32, src_h: u32, geom: &GeometryParams, optics: &OpticsParams) -> Self {
        let long = src_w.max(src_h).max(1) as f32;
        let src = [src_w as f32 / long, src_h as f32 / long];
        let odd = geom.rotate_90 % 2 == 1;
        let frame = if odd { [src[1], src[0]] } else { src };
        let crop = geom.crop.clamped();
        let rad = (-geom.straighten_deg).to_radians();
        let p = &geom.perspective;
        let asp = (p.aspect / 100.0 * 0.4).exp2();
        let mut map = Self {
            crop: [crop.x, crop.y, crop.w, crop.h],
            frame,
            src,
            rotate_90: geom.rotate_90 % 4,
            flip_h: geom.flip_h,
            flip_v: geom.flip_v,
            cos_a: rad.cos(),
            sin_a: rad.sin(),
            stretch: [1.0 / asp, asp],
            persp: [
                p.horizontal / 100.0 * 0.6 / frame[0],
                p.vertical / 100.0 * 0.6 / frame[1],
            ],
            offset: [0.0; 2],
            scale: 1.0,
            distort: optics.distortion / 100.0 * 0.16,
            warped: geom.straighten_deg.abs() > 1e-4
                || !p.is_identity()
                || optics.distortion != 0.0,
        };
        if map.warped {
            map.scale = map.fill_scale();
            map.scale *= 100.0 / p.scale.clamp(50.0, 150.0);
            map.offset = [
                -p.offset_x / 100.0 * 0.5 * frame[0],
                p.offset_y / 100.0 * 0.5 * frame[1],
            ];
        }
        map
    }

    /// Largest zoom factor at which no output edge leaves the source.
    fn fill_scale(&self) -> f32 {
        let inside = |s: f32| {
            let mut m = *self;
            m.scale = s;
            m.crop = [0.0, 0.0, 1.0, 1.0];
            (0..=16).all(|i| {
                let t = i as f32 / 16.0;
                [[t, 0.0], [t, 1.0], [0.0, t], [1.0, t]].iter().all(|&uv| {
                    let [x, y] = m.to_source(uv);
                    x >= -1e-4 && y >= -1e-4 && x <= self.src[0] + 1e-4 && y <= self.src[1] + 1e-4
                })
            })
        };
        if inside(1.0) {
            return 1.0;
        }
        let (mut lo, mut hi) = (0.1, 1.0);
        for _ in 0..22 {
            let mid = 0.5 * (lo + hi);
            if inside(mid) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        lo
    }

    /// Source size in long-edge units.
    pub fn source_extent(&self) -> [f32; 2] {
        self.src
    }

    pub(crate) fn is_warped(&self) -> bool {
        self.warped
    }

    /// Normalized output `[u, v]` → source space.
    #[inline(always)]
    pub fn to_source(&self, uv: [f32; 2]) -> [f32; 2] {
        let mut u = self.crop[0] + uv[0] * self.crop[2];
        let mut v = self.crop[1] + uv[1] * self.crop[3];
        if self.warped {
            let dx = ((u - 0.5) * self.frame[0] + self.offset[0]) * self.scale;
            let dy = ((v - 0.5) * self.frame[1] + self.offset[1]) * self.scale;
            let rx = (dx * self.cos_a - dy * self.sin_a) * self.stretch[0];
            let ry = (dx * self.sin_a + dy * self.cos_a) * self.stretch[1];
            let w = 1.0 / crate::math::fmax(1.0 + rx * self.persp[0] + ry * self.persp[1], 0.05);
            u = rx * w / self.frame[0] + 0.5;
            v = ry * w / self.frame[1] + 0.5;
        }
        if self.flip_h {
            u = 1.0 - u;
        }
        if self.flip_v {
            v = 1.0 - v;
        }
        let (su, sv) = match self.rotate_90 {
            1 => (v, 1.0 - u),
            2 => (1.0 - u, 1.0 - v),
            3 => (1.0 - v, u),
            _ => (u, v),
        };
        let mut x = (su - 0.5) * self.src[0];
        let mut y = (sv - 0.5) * self.src[1];
        if self.distort != 0.0 {
            let k = 1.0 + self.distort * self.radius2(x, y);
            x *= k;
            y *= k;
        }
        [x + 0.5 * self.src[0], y + 0.5 * self.src[1]]
    }

    /// Squared distance from the lens axis, `1` at the source corners.
    #[inline(always)]
    pub(crate) fn radius2(&self, cx: f32, cy: f32) -> f32 {
        (cx * cx + cy * cy) * 4.0 / (self.src[0] * self.src[0] + self.src[1] * self.src[1])
    }

    /// Source space → normalized output, solved numerically so it always inverts `to_source`.
    pub fn from_source(&self, p: [f32; 2]) -> [f32; 2] {
        let mut uv = [0.5_f32, 0.5];
        for _ in 0..12 {
            let at = self.to_source(uv);
            let e = [p[0] - at[0], p[1] - at[1]];
            if e[0].abs() + e[1].abs() < 1e-6 {
                break;
            }
            const H: f32 = 2e-3;
            let du = self.to_source([uv[0] + H, uv[1]]);
            let dv = self.to_source([uv[0], uv[1] + H]);
            let j = [
                (du[0] - at[0]) / H,
                (dv[0] - at[0]) / H,
                (du[1] - at[1]) / H,
                (dv[1] - at[1]) / H,
            ];
            let det = j[0] * j[3] - j[1] * j[2];
            if det.abs() < 1e-9 {
                break;
            }
            uv[0] += ((e[0] * j[3] - e[1] * j[1]) / det).clamp(-1.0, 1.0);
            uv[1] += ((e[1] * j[0] - e[0] * j[2]) / det).clamp(-1.0, 1.0);
        }
        uv
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use enki_core::recipe::CropRect;

    fn geom() -> GeometryParams {
        let mut g = GeometryParams {
            straighten_deg: 7.0,
            rotate_90: 1,
            flip_h: true,
            crop: CropRect {
                x: 0.1,
                y: 0.2,
                w: 0.7,
                h: 0.6,
            },
            ..Default::default()
        };
        g.perspective.vertical = 40.0;
        g.perspective.horizontal = -20.0;
        g
    }

    #[test]
    fn inverse_round_trips_through_every_transform() {
        let optics = OpticsParams {
            distortion: 60.0,
            ..Default::default()
        };
        let m = ViewMap::new(6000, 4000, &geom(), &optics);
        for uv in [[0.1, 0.1], [0.5, 0.5], [0.92, 0.3], [0.2, 0.97]] {
            let back = m.from_source(m.to_source(uv));
            assert!(
                (back[0] - uv[0]).abs() < 1e-3 && (back[1] - uv[1]).abs() < 1e-3,
                "{uv:?} -> {back:?}"
            );
        }
    }

    #[test]
    fn quarter_turns_and_mirrors_keep_the_framed_content() {
        let g = geom();
        let optics = OpticsParams::default();
        let old = ViewMap::new(3000, 2000, &g, &optics);
        let check = |edit: fn(&mut GeometryParams), back: fn([f32; 2]) -> [f32; 2]| {
            let mut e = g;
            edit(&mut e);
            let new = ViewMap::new(3000, 2000, &e, &optics);
            for uv in [[0.1, 0.2], [0.8, 0.3], [0.5, 0.9]] {
                let (a, b) = (new.to_source(uv), old.to_source(back(uv)));
                assert!((a[0] - b[0]).abs() < 1e-3, "{a:?} vs {b:?}");
                assert!((a[1] - b[1]).abs() < 1e-3, "{a:?} vs {b:?}");
            }
        };
        check(GeometryParams::rotate_cw, |[u, v]| [v, 1.0 - u]);
        check(GeometryParams::rotate_ccw, |[u, v]| [1.0 - v, u]);
        check(GeometryParams::mirror_h, |[u, v]| [1.0 - u, v]);
        check(GeometryParams::mirror_v, |[u, v]| [u, 1.0 - v]);
    }

    #[test]
    fn default_scale_never_samples_outside_the_source() {
        for (dist, deg) in [(80.0, 0.0), (-80.0, 12.0), (0.0, 45.0)] {
            let mut g = geom();
            g.crop = CropRect::default();
            g.straighten_deg = deg;
            let optics = OpticsParams {
                distortion: dist,
                ..Default::default()
            };
            let m = ViewMap::new(6000, 4000, &g, &optics);
            for i in 0..=40 {
                let t = i as f32 / 40.0;
                for uv in [[t, 0.0], [t, 1.0], [0.0, t], [1.0, t]] {
                    let [x, y] = m.to_source(uv);
                    assert!((-0.002..=1.002).contains(&x), "{x}");
                    assert!((-0.002..=0.669).contains(&y), "{y}");
                }
            }
        }
    }
}
