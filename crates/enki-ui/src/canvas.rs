//! Photo canvas: image blit, comparison, and on-canvas tool overlays.

use enki_codec::config::CanvasMat;
use enki_core::local::MaskShape;
use enki_core::slider::{ToolField, size_to_radius};
use enki_core::theme::Rgba8;
use rayon::prelude::*;
use tiny_skia::PixmapMut;

use crate::ToolCategory;
use crate::paint::{Area, FontWeight, Ui, WHITE, with_alpha};
use crate::state::{ActiveDrag, CropGuide, DarkroomState, HitTarget, Picker};
use crate::tools::MaskHandle;

/// Packed 8-bit pixels with 3 or 4 channels.
pub struct Bitmap<'a> {
    pub data: &'a [u8],
    pub width: u32,
    pub height: u32,
    pub channels: usize,
}

/// Bilinearly scales `src` into `dst` (physical pixels), clipped to `clip`.
pub fn blit(pm: &mut PixmapMut<'_>, src: &Bitmap<'_>, dst: Area, clip: Area) {
    let (sw, sh, ch) = (src.width as usize, src.height as usize, src.channels);
    if sw == 0 || sh == 0 || dst.w < 1.0 || dst.h < 1.0 || src.data.len() < sw * sh * ch {
        return;
    }
    let stride = pm.width() as usize * 4;
    let bounds = Area::new(0.0, 0.0, pm.width() as f32, pm.height() as f32);
    let vis = dst.intersect(clip).intersect(bounds);
    let (x0, x1) = (vis.x.round() as usize, vis.right().round() as usize);
    let (y0, y1) = (vis.y.round() as usize, vis.bottom().round() as usize);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let axis = |p: usize, origin: f32, len: f32, n: usize| {
        let v = ((p as f32 + 0.5 - origin) / len * n as f32 - 0.5).clamp(0.0, (n - 1) as f32);
        let i = v as usize;
        (i, (i + 1).min(n - 1), ((v - i as f32) * 256.0) as u32)
    };
    let one_to_one = (dst.w - sw as f32).abs() < 0.5 && (dst.h - sh as f32).abs() < 0.5;
    let cols: Vec<(usize, usize, u32)> = (x0..x1)
        .map(|px| {
            let (a, b, f) = axis(px, dst.x, dst.w, sw);
            (a * ch, b * ch, f)
        })
        .collect();
    let rows = &mut pm.data_mut()[y0 * stride..y1 * stride];
    rows.par_chunks_mut(stride)
        .enumerate()
        .for_each(|(r, row)| {
            let (ya, yb, fy) = axis(y0 + r, dst.y, dst.h, sh);
            let line = |y: usize| &src.data[y * sw * ch..(y + 1) * sw * ch];
            let (top, bottom) = (line(ya), line(yb));
            let out = row[x0 * 4..x1 * 4].as_chunks_mut::<4>().0.iter_mut();
            if one_to_one {
                let near = line(if fy >= 128 { yb } else { ya });
                for (px, &(a, b, f)) in out.zip(&cols) {
                    let i = if f >= 128 { b } else { a };
                    px[..3].copy_from_slice(&near[i..i + 3]);
                    px[3] = 255;
                }
                return;
            }
            for (px, &(a, b, fx)) in out.zip(&cols) {
                let (tl, tr) = (&top[a..a + 3], &top[b..b + 3]);
                let (bl, br) = (&bottom[a..a + 3], &bottom[b..b + 3]);
                for c in 0..3 {
                    let t = tl[c] as u32 * (256 - fx) + tr[c] as u32 * fx;
                    let u = bl[c] as u32 * (256 - fx) + br[c] as u32 * fx;
                    px[c] = ((t * (256 - fy) + u * fy + (1 << 15)) >> 16) as u8;
                }
                px[3] = 255;
            }
        });
}

fn px(a: Area, s: f32) -> Area {
    let (x, y) = ((a.x * s).round(), (a.y * s).round());
    Area::new(
        x,
        y,
        (a.right() * s).round() - x,
        (a.bottom() * s).round() - y,
    )
}

pub fn draw_canvas(ui: &mut Ui<'_, '_>, st: &DarkroomState) {
    let area = st.canvas_area;
    let mat = match st.canvas_mat() {
        CanvasMat::Theme => ui.pal.bg,
        CanvasMat::NeutralGray => Rgba8::rgb(0x77, 0x77, 0x77),
        CanvasMat::Black => Rgba8::rgb(0, 0, 0),
    };
    ui.rect(area, mat);
    ui.hit(area, HitTarget::Canvas);
    let Some(frame) = &st.preview else {
        draw_empty(ui, st, area);
        return;
    };

    let s = ui.s;
    let img = st.image_area;
    let clip = px(area, s);
    let full = Bitmap {
        data: &frame.rgba,
        width: frame.width,
        height: frame.height,
        channels: 4,
    };
    let detail = st.detail.as_ref().map(|d| {
        let [x, y, w, h] = d.view.rect.map(|v| v as f32);
        let origin = px(img, s);
        (d, Area::new(origin.x + x, origin.y + y, w, h))
    });
    blit(ui.pm, &full, px(img, s), clip);
    if let Some((d, at)) = &detail {
        let near = Bitmap {
            data: &d.frame.rgba,
            width: d.frame.width,
            height: d.frame.height,
            channels: 4,
        };
        blit(ui.pm, &near, *at, clip);
    }

    if let (Some(split), Some(orig)) = (st.split_wipe, &st.original_preview) {
        let x = img.x + img.w * split;
        let left = px(
            area.intersect(Area::new(area.x, area.y, x - area.x, area.h)),
            s,
        );
        let before = Bitmap {
            data: &orig.rgba,
            width: orig.width,
            height: orig.height,
            channels: 4,
        };
        blit(ui.pm, &before, px(img, s), left);
        if let Some((d, at)) = &detail
            && let Some(o) = &d.original
        {
            let near = Bitmap {
                data: &o.rgba,
                width: o.width,
                height: o.height,
                channels: 4,
            };
            blit(ui.pm, &near, *at, left);
        }
        draw_split(ui, img.intersect(area), x);
    } else if st.show_before {
        badge(
            ui,
            img.intersect(area).x + 13.0,
            img.intersect(area).y + 13.0,
            "BEFORE",
        );
    }

    if st.peek.is_some() || st.show_before {
        return;
    }
    match st.active_tool {
        ToolCategory::Crop => draw_crop(ui, st),
        ToolCategory::Masking => draw_mask(ui, st),
        ToolCategory::Heal => draw_heals(ui, st),
        _ => {}
    }
    if st.guides_visible() && st.active_tool != ToolCategory::Crop {
        grid(ui, img, 8, 5, 90);
    }
    draw_hint(ui, st, area);
}

fn draw_empty(ui: &mut Ui<'_, '_>, st: &DarkroomState, area: Area) {
    let (cx, cy) = (area.cx(), area.cy());
    let pal = ui.pal;
    if st.loading {
        let thumb = st
            .filmstrip_index
            .and_then(|i| st.filmstrip.get(i)?.thumb.as_ref());
        if let Some(t) = thumb {
            let k = ((area.w - 48.0) / t.width as f32).min((area.h - 48.0) / t.height as f32);
            let (w, h) = (t.width as f32 * k, t.height as f32 * k);
            let bmp = Bitmap {
                data: &t.rgb,
                width: t.width,
                height: t.height,
                channels: 3,
            };
            let dst = Area::new(cx - w * 0.5, cy - h * 0.5, w, h);
            blit(ui.pm, &bmp, px(dst, ui.s), px(area, ui.s));
        }
        badge_centered(ui, cx, area.bottom() - 40.0, "Loading…");
        return;
    }
    if st.error_message.is_some() {
        return;
    }
    ui.brand_mark(cx - 28.0, cy - 84.0, 56.0);
    ui.label_center(
        "Open a photo to start editing",
        cx,
        cy + 6.0,
        FontWeight::SemiBold,
        15.0,
        pal.text,
    );
    let line = "Click here, press O, or drop photos on the window";
    ui.label_center(line, cx, cy + 28.0, FontWeight::Regular, 11.5, pal.muted);
}

fn badge(ui: &mut Ui<'_, '_>, x: f32, y: f32, text: &str) -> f32 {
    let w = ui.measure(text, FontWeight::SemiBold, 9.5) + 20.0;
    ui.fill(Area::new(x, y, w, 22.0), 7.0, Rgba8::rgba(20, 20, 20, 205));
    ui.label(text, x + 10.0, y + 14.5, FontWeight::SemiBold, 9.5, WHITE);
    w
}

fn badge_centered(ui: &mut Ui<'_, '_>, cx: f32, y: f32, text: &str) {
    let w = ui.measure(text, FontWeight::SemiBold, 9.5) + 20.0;
    badge(ui, cx - w * 0.5, y, text);
}

fn draw_split(ui: &mut Ui<'_, '_>, vis: Area, x: f32) {
    if x > vis.x + 80.0 {
        badge(ui, vis.x + 13.0, vis.y + 13.0, "BEFORE");
    }
    if x < vis.right() - 80.0 {
        let w = ui.measure("AFTER", FontWeight::SemiBold, 9.5) + 20.0;
        badge(ui, vis.right() - w - 13.0, vis.y + 13.0, "AFTER");
    }
    let cy = vis.cy();
    ui.overlay_line(&[[x, vis.y], [x, vis.bottom()]], false, 1.2);
    ui.dot(x, cy, 12.5, WHITE);
    ui.dot(x, cy, 11.0, Rgba8::rgb(0x1B, 0x1B, 0x1B));
    ui.dot(x, cy, 2.4, ui.pal.red);
    ui.hit(
        Area::new(x - 10.0, vis.y, 20.0, vis.h),
        HitTarget::SplitDivider,
    );
}

/// Short instruction while a sampling tool or placement is active.
fn draw_hint(ui: &mut Ui<'_, '_>, st: &DarkroomState, area: Area) {
    let hint = match st.picker {
        Some(Picker::WhiteBalance) => "Click something that should be neutral gray",
        Some(Picker::PointColor) => "Click the color you want to adjust",
        Some(Picker::MaskColor) => "Click the color to select",
        Some(Picker::MaskLuma) => "Click the brightness to select",
        None if st.tat.is_some() => "Drag up or down on a color in the photo",
        None if st.place_pending => "Drag on the photo to place the mask",
        None if st.loading => "Showing the camera preview while the RAW file develops…",
        _ => return,
    };
    let w = ui.measure(hint, FontWeight::Medium, 11.0) + 26.0;
    let a = Area::new(area.cx() - w * 0.5, area.bottom() - 42.0, w, 28.0);
    ui.fill(a, 9.0, Rgba8::rgba(20, 20, 20, 220));
    ui.label_center(hint, a.cx(), a.cy() + 4.0, FontWeight::Medium, 11.0, WHITE);
}

fn grid(ui: &mut Ui<'_, '_>, r: Area, cols: usize, rows: usize, alpha: u8) {
    let c = Rgba8::rgba(255, 255, 255, alpha);
    for i in 1..cols {
        let x = r.x + r.w * i as f32 / cols as f32;
        ui.rect(Area::new(x, r.y, 1.0 / ui.s, r.h), c);
    }
    for i in 1..rows {
        let y = r.y + r.h * i as f32 / rows as f32;
        ui.rect(Area::new(r.x, y, r.w, 1.0 / ui.s), c);
    }
}

fn draw_crop(ui: &mut Ui<'_, '_>, st: &DarkroomState) {
    let img = st.image_area;
    let r = st.crop_screen();
    let dim = Rgba8::rgba(0, 0, 0, 150);
    ui.rect(Area::new(img.x, img.y, img.w, r.y - img.y), dim);
    ui.rect(
        Area::new(img.x, r.bottom(), img.w, img.bottom() - r.bottom()),
        dim,
    );
    ui.rect(Area::new(img.x, r.y, r.x - img.x, r.h), dim);
    ui.rect(Area::new(r.right(), r.y, img.right() - r.right(), r.h), dim);

    if st.guides_visible() {
        grid(ui, r, 9, 6, 80);
    } else {
        match st.crop_guide {
            CropGuide::Thirds => grid(ui, r, 3, 3, 110),
            CropGuide::Grid => grid(ui, r, 6, 6, 90),
            CropGuide::Golden => {
                let c = Rgba8::rgba(255, 255, 255, 110);
                for k in [0.381_966, 0.618_034] {
                    ui.rect(Area::new(r.x + r.w * k, r.y, 1.0 / ui.s, r.h), c);
                    ui.rect(Area::new(r.x, r.y + r.h * k, r.w, 1.0 / ui.s), c);
                }
            }
            CropGuide::Off => {}
        }
    }
    let corners = [
        [r.x, r.y],
        [r.right(), r.y],
        [r.right(), r.bottom()],
        [r.x, r.bottom()],
    ];
    ui.overlay_line(&corners, true, 1.1);
    let len = (r.w.min(r.h) * 0.25).min(20.0);
    for [x, y] in corners {
        let (dx, dy) = (
            if x == r.x { len } else { -len },
            if y == r.y { len } else { -len },
        );
        ui.overlay_line(&[[x + dx, y], [x, y], [x, y + dy]], false, 3.2);
    }
    for (a, b) in [
        ([r.cx() - len * 0.6, r.y], [r.cx() + len * 0.6, r.y]),
        (
            [r.cx() - len * 0.6, r.bottom()],
            [r.cx() + len * 0.6, r.bottom()],
        ),
        ([r.x, r.cy() - len * 0.6], [r.x, r.cy() + len * 0.6]),
        (
            [r.right(), r.cy() - len * 0.6],
            [r.right(), r.cy() + len * 0.6],
        ),
    ] {
        ui.overlay_line(&[a, b], false, 3.2);
    }
    if matches!(st.drag, Some(ActiveDrag::Crop { .. }))
        && let Some((w, h)) = st.view_dims()
    {
        let c = st.recipe.geometry.crop;
        let size = |v: u32, k: f32| (v as f32 * k).round() as u32;
        let text = format!("{} × {}", size(w, c.w), size(h, c.h));
        badge_centered(ui, r.cx(), r.y + 10.0, &text);
    } else if matches!(st.drag, Some(ActiveDrag::Rotate { .. })) {
        let text = format!("{:+.1}°", st.recipe.geometry.straighten_deg);
        badge_centered(ui, r.cx(), r.cy() - 11.0, &text);
    }
}

fn draw_mask(ui: &mut Ui<'_, '_>, st: &DarkroomState) {
    let (Some(map), Some(shape)) = (st.view_map(), st.active_shape()) else {
        return;
    };
    match shape {
        MaskShape::Linear { from, to } if !st.place_pending => {
            let (a, b) = (st.screen_of(&map, *from), st.screen_of(&map, *to));
            let d = [b[0] - a[0], b[1] - a[1]];
            let len = d[0].hypot(d[1]).max(1.0);
            let reach = st.image_area.w + st.image_area.h;
            let n = [-d[1] / len * reach, d[0] / len * reach];
            let mid = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
            for (p, w) in [(a, 1.3), (mid, 0.8), (b, 1.3)] {
                ui.overlay_line(
                    &[[p[0] - n[0], p[1] - n[1]], [p[0] + n[0], p[1] + n[1]]],
                    false,
                    w,
                );
            }
            ui.overlay_line(&[a, b], false, 1.0);
        }
        MaskShape::Radial {
            center,
            radius,
            angle_deg,
            feather,
        } if !st.place_pending => {
            let edge = st.ellipse_outline(&map, *center, *radius, *angle_deg);
            ui.overlay_line(&edge, true, 1.3);
            let k = 1.0 - feather / 100.0;
            if k > 0.05 {
                let inner = [radius[0] * k, radius[1] * k];
                let ring = st.ellipse_outline(&map, *center, inner, *angle_deg);
                ui.polyline(&ring, true, Rgba8::rgba(255, 255, 255, 130), 0.9);
            }
        }
        MaskShape::Brush { .. } => {
            let erase = st.brush_erase != st.alt_held;
            let size = (
                st.tool(ToolField::BrushSize),
                st.tool(ToolField::BrushFeather),
            );
            brush_cursor(ui, st, size_to_radius(size.0), size.1, erase);
        }
        _ => {}
    }
    if st.place_pending {
        return;
    }
    let handles = st.mask_handles(&map);
    if let Some((_, arm)) = handles.iter().find(|(h, _)| *h == MaskHandle::Rotate)
        && let Some((_, edge)) = handles.iter().find(|(h, _)| *h == MaskHandle::RadiusX)
    {
        ui.overlay_line(&[*edge, *arm], false, 1.0);
    }
    for (h, p) in handles {
        ui.overlay_pin(p, h == MaskHandle::Move);
    }
}

fn brush_cursor(ui: &mut Ui<'_, '_>, st: &DarkroomState, radius: f32, feather: f32, erase: bool) {
    let p = st.pointer;
    let vis = st.image_area.intersect(st.canvas_area);
    if st.hovered != Some(HitTarget::Canvas) || !vis.contains(p[0], p[1]) || st.space_held {
        return;
    }
    let (Some(map), Some(src)) = (st.view_map(), st.source_at(p)) else {
        return;
    };
    let ring = st.circle_outline(&map, src, radius);
    ui.overlay_line(&ring, true, 1.2);
    let core = radius * (1.0 - feather / 100.0);
    if core > radius * 0.05 && feather > 0.0 {
        let ring = st.circle_outline(&map, src, core);
        ui.polyline(&ring, true, Rgba8::rgba(255, 255, 255, 140), 0.9);
    }
    let [x, y] = p;
    ui.overlay_line(&[[x - 4.0, y], [x + 4.0, y]], false, 1.1);
    if !erase {
        ui.overlay_line(&[[x, y - 4.0], [x, y + 4.0]], false, 1.1);
    }
}

fn draw_heals(ui: &mut Ui<'_, '_>, st: &DarkroomState) {
    let Some(map) = st.view_map() else {
        return;
    };
    let to_screen = |p: [f32; 2]| st.screen_of(&map, p);
    let native = st.image_area.w / map.source_extent()[0].max(0.01);
    if let Some(ActiveDrag::HealPaint { points }) = &st.drag {
        let r = size_to_radius(st.tool(ToolField::HealSize));
        stroke(
            ui,
            points.iter().map(|p| to_screen(*p)).collect(),
            r * native,
        );
    }
    for (i, h) in st.recipe.heals.iter().enumerate() {
        let Some(first) = h.points.first() else {
            continue;
        };
        let target = to_screen(*first);
        if st.selected_heal != Some(i) {
            ui.overlay_pin(target, false);
            continue;
        }
        let moved = [first[0] + h.offset[0], first[1] + h.offset[1]];
        let source = to_screen(moved);
        for (c, w) in [(*first, 1.4), (moved, 1.0)] {
            let ring = st.circle_outline(&map, c, h.radius);
            ui.overlay_line(&ring, true, w);
        }
        ui.overlay_line(&[source, target], false, 1.0);
        ui.overlay_pin(target, true);
        ui.dot(source[0], source[1], 6.4, Rgba8::rgba(0, 0, 0, 130));
        ui.ring(source[0], source[1], 4.6, WHITE, 2.0);
    }
    if st.drag.is_none() && st.heal_at(st.pointer).is_none() {
        let radius = size_to_radius(st.tool(ToolField::HealSize));
        brush_cursor(ui, st, radius, st.tool(ToolField::HealFeather), true);
    }
}

fn stroke(ui: &mut Ui<'_, '_>, pts: Vec<[f32; 2]>, radius: f32) {
    let c = with_alpha(WHITE, 120);
    if let [p] = pts.as_slice() {
        ui.dot(p[0], p[1], radius, c);
    } else {
        ui.polyline(&pts, false, c, radius * 2.0);
    }
}
