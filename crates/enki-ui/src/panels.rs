//! Right-hand inspector: one scrollable panel per tool under a pinned histogram.

use enki_core::color::oklab_to_linear_srgb;
use enki_core::curve::{CurveChannel, CurvePoint, MonotoneSpline, ToneCurveParams};
use enki_core::local::{MaskKind, MaskOp, MaskShape, PointColor, WbPreset};
use enki_core::lut::BuiltinLut;
use enki_core::recipe::{AspectPreset, EditRecipe, GradingWheelKind, HslChannel, LutPlacement};
use enki_core::slider::{
    DetailField, HealField, LocalField, OpticsField, PerspectiveField, PointField, ShapeField,
    SliderId, ToolField,
};
use enki_core::storage::StoragePolicy;
use enki_core::theme::Rgba8;

use crate::ToolCategory;
use crate::canvas::{Bitmap, blit};
use crate::icons::Icon;
use crate::paint::{Area, CH_BLUE, CH_GREEN, CH_RED, FontWeight, Ui, with_alpha};
use crate::state::{
    ColorSubTab, CopyMaskField, CropGuide, CurveMode, CurvePreset, DarkroomState, GradingViewMode,
    HitTarget, LightSubTab, MaskSubTab, Picker, TextTarget,
};
use crate::tools::{TatMode, op_symbol};
use crate::widgets::Segment;

pub const HEADER_H: f32 = 138.0;
pub const CURVE_PAD: f32 = 10.0;
const PAD: f32 = 14.0;

pub fn icon_for(tool: ToolCategory) -> Icon {
    match tool {
        ToolCategory::Auto => Icon::Auto,
        ToolCategory::Crop => Icon::Crop,
        ToolCategory::Light => Icon::Light,
        ToolCategory::Color => Icon::Color,
        ToolCategory::Lut => Icon::Lut,
        ToolCategory::Effects => Icon::Effects,
        ToolCategory::Detail => Icon::Detail,
        ToolCategory::Optics => Icon::Optics,
        ToolCategory::Masking => Icon::Masking,
        ToolCategory::Heal => Icon::Heal,
        ToolCategory::Presets => Icon::Presets,
        ToolCategory::Versions => Icon::Versions,
    }
}

pub const fn title_for(tool: ToolCategory) -> &'static str {
    match tool {
        ToolCategory::Auto => "AUTO",
        ToolCategory::Crop => "CROP & PERSPECTIVE",
        ToolCategory::Light => "LIGHT",
        ToolCategory::Color => "COLOR",
        ToolCategory::Lut => "LUT",
        ToolCategory::Effects => "EFFECTS",
        ToolCategory::Detail => "DETAIL",
        ToolCategory::Optics => "OPTICS",
        ToolCategory::Masking => "MASKING",
        ToolCategory::Heal => "HEALING",
        ToolCategory::Presets => "PRESETS",
        ToolCategory::Versions => "VERSIONS & FILES",
    }
}

fn swatch(lab: [f32; 3]) -> Rgba8 {
    let [r, g, b] = oklab_to_linear_srgb(lab).map(|v| {
        let v = enki_core::color::linear_to_srgb(v.clamp(0.0, 1.0));
        (v * 255.0 + 0.5) as u8
    });
    Rgba8::rgb(r, g, b)
}

/// Running layout position inside the scrolling panel.
struct Flow {
    x: f32,
    y: f32,
    w: f32,
}

impl Flow {
    fn row(&mut self, h: f32, gap: f32) -> Area {
        let a = Area::new(self.x, self.y, self.w, h);
        self.y += h + gap;
        a
    }

    /// `row` split into two equal cells.
    fn pair(&mut self, h: f32, gap: f32) -> (Area, Area) {
        let a = self.row(h, gap);
        let w = (a.w - 6.0) * 0.5;
        (
            Area::new(a.x, a.y, w, h),
            Area::new(a.x + w + 6.0, a.y, w, h),
        )
    }

    fn heading(&mut self, ui: &mut Ui<'_, '_>, text: &str) {
        ui.heading(text, self.x, self.y);
        self.y += 18.0;
    }

    fn note(&mut self, ui: &mut Ui<'_, '_>, text: &str) {
        ui.note(text, self.x, self.y);
        self.y += 16.0;
    }

    fn rule(&mut self, ui: &mut Ui<'_, '_>) {
        ui.hline(self.x, self.y + 3.0, self.w);
        self.y += 15.0;
    }

    fn sliders(
        &mut self,
        ui: &mut Ui<'_, '_>,
        st: &DarkroomState,
        ids: impl IntoIterator<Item = SliderId>,
    ) {
        for id in ids {
            self.y += ui.slider(st, id, self.x, self.y, self.w);
        }
        self.y += 3.0;
    }

    fn grid(&mut self, ui: &mut Ui<'_, '_>, cols: usize, items: &[Segment<'_>]) {
        self.y += ui.pill_grid(self.x, self.y, self.w, cols, items) + 5.0;
    }
}

/// Draws the scrolling panel body and returns its full content height.
pub fn draw_body(ui: &mut Ui<'_, '_>, st: &DarkroomState, area: Area) -> f32 {
    ui.rect(area, ui.pal.panel);
    let view = Area::new(area.x, area.y + HEADER_H, area.w, area.h - HEADER_H);
    ui.clip = Some(view);
    ui.hit(view, HitTarget::Inspector);
    let top = view.y + 4.0 - st.inspector_scroll;
    let mut f = Flow {
        x: area.x + PAD,
        y: top,
        w: area.w - PAD * 2.0,
    };
    match st.active_tool {
        ToolCategory::Auto => auto(ui, st, &mut f),
        ToolCategory::Crop => crop(ui, st, &mut f),
        ToolCategory::Light => light(ui, st, &mut f),
        ToolCategory::Color => color(ui, st, &mut f),
        ToolCategory::Lut => lut(ui, st, &mut f),
        ToolCategory::Effects => effects(ui, st, &mut f),
        ToolCategory::Detail => detail(ui, st, &mut f),
        ToolCategory::Optics => optics(ui, st, &mut f),
        ToolCategory::Masking => masking(ui, st, &mut f),
        ToolCategory::Heal => healing(ui, st, &mut f),
        ToolCategory::Presets => presets(ui, st, &mut f),
        ToolCategory::Versions => versions(ui, st, &mut f),
    }
    let used = f.y - top + 16.0;
    if used > view.h {
        let len = (view.h * view.h / used).max(28.0);
        let t = (st.inspector_scroll / (used - view.h)).clamp(0.0, 1.0);
        let bar = Area::new(area.right() - 5.0, view.y + t * (view.h - len), 3.0, len);
        ui.fill(bar, 1.5, ui.pal.line_strong);
        ui.hit(
            Area::new(area.right() - 9.0, view.y, 9.0, view.h),
            HitTarget::InspectorScroll,
        );
    }
    ui.clip = None;
    used
}

/// Pinned histogram and panel title, painted over scrolled content.
pub fn draw_header(ui: &mut Ui<'_, '_>, st: &DarkroomState, area: Area) {
    let pal = ui.pal;
    let head = Area::new(area.x, area.y, area.w, HEADER_H);
    ui.rect(head, pal.panel);
    ui.rect(Area::new(area.x, area.y, 1.0, area.h), pal.line);
    ui.hit(head, HitTarget::Inspector);
    let x = area.x + PAD;
    let w = area.w - PAD * 2.0;
    histogram(ui, st, Area::new(x, area.y + 12.0, w, 84.0));

    let ty = area.y + 109.0;
    ui.fill(Area::new(x, ty + 2.0, 2.5, 13.0), 1.2, pal.red);
    ui.label(
        title_for(st.active_tool),
        x + 9.0,
        ty + 13.0,
        FontWeight::SemiBold,
        11.0,
        pal.text,
    );
    let resettable = !matches!(
        st.active_tool,
        ToolCategory::Auto | ToolCategory::Presets | ToolCategory::Versions
    );
    if resettable && st.panel_modified() {
        let hov = ui.is_hovered(HitTarget::ResetActivePanel);
        let c = if hov { pal.text } else { pal.muted };
        ui.label_right("Reset", x + w, ty + 13.0, FontWeight::Medium, 11.0, c);
        ui.hit(
            Area::new(x + w - 42.0, ty, 46.0, 19.0),
            HitTarget::ResetActivePanel,
        );
    }
}

fn histogram(ui: &mut Ui<'_, '_>, st: &DarkroomState, a: Area) {
    let pal = ui.pal;
    ui.card(a, 10.0, pal.surface, pal.line);
    let g = Area::new(a.x + 6.0, a.y + 6.0, a.w - 12.0, a.h - 12.0);
    for i in 1..4 {
        ui.rect(
            Area::new(g.x + g.w * i as f32 / 4.0, g.y, 1.0, g.h),
            pal.line,
        );
    }
    let Some(frame) = &st.preview else {
        return;
    };
    let h = &frame.histogram;
    let peak = (h.peak_interior().max(1) as f32).sqrt();
    let alpha = if pal.panel.r > 128 { 90 } else { 70 };
    for (bins, c) in [(&h.r, CH_RED), (&h.g, CH_GREEN), (&h.b, CH_BLUE)] {
        let mut pts: Vec<[f32; 2]> = (0..128)
            .map(|i| {
                let v = bins[i * 2].max(bins[i * 2 + 1]) as f32;
                let y = (v.sqrt() / peak).min(1.0) * g.h;
                [g.x + i as f32 / 127.0 * g.w, g.bottom() - y]
            })
            .collect();
        ui.polyline(&pts, false, with_alpha(c, 210), 1.0);
        pts.push([g.right(), g.bottom()]);
        pts.push([g.x, g.bottom()]);
        ui.polygon(&pts, with_alpha(c, alpha));
    }
    for (x, n, c) in [
        (a.x + 10.0, h.shadow_clipped, CH_BLUE),
        (a.right() - 10.0, h.highlight_clipped, CH_RED),
    ] {
        let on = n > (frame.width as u64 * frame.height as u64) / 2000;
        ui.dot(x, a.y + 10.0, 3.0, if on { c } else { pal.line_strong });
        if st.show_clipping {
            ui.ring(x, a.y + 10.0, 5.0, pal.text, 1.0);
        }
    }
    ui.hit(a, HitTarget::HistogramToggleClip);
}

fn auto(ui: &mut Ui<'_, '_>, _st: &DarkroomState, f: &mut Flow) {
    ui.button(f.row(34.0, 6.0), "Auto Tone", HitTarget::AutoTone, false);
    f.note(ui, "Balances exposure, contrast, and tonal range.");
    f.y += 8.0;
    ui.button(
        f.row(34.0, 6.0),
        "Auto White Balance",
        HitTarget::AutoWb,
        false,
    );
    f.note(ui, "Neutralizes the color cast of the photo.");
    f.y += 8.0;
    ui.button(
        f.row(34.0, 6.0),
        "Remove Color Fringing",
        HitTarget::AutoCa,
        false,
    );
    f.note(ui, "Measures and aligns the red and blue channels.");
}

fn crop(ui: &mut Ui<'_, '_>, st: &DarkroomState, f: &mut Flow) {
    let g = &st.recipe.geometry;
    f.heading(ui, "ASPECT RATIO");
    let items: Vec<_> = AspectPreset::ALL
        .iter()
        .map(|&p| Segment::new(p.label(), HitTarget::AspectPreset(p), g.aspect_preset == p))
        .collect();
    f.grid(ui, 3, &items);
    ui.toggle(
        f.row(22.0, 6.0),
        "Lock aspect ratio",
        st.aspect_locked,
        HitTarget::AspectLock,
    );
    f.sliders(ui, st, [SliderId::Straighten]);

    let r = f.row(30.0, 10.0);
    let w = (r.w - 18.0) / 4.0;
    for (i, (icon, target, on)) in [
        (Icon::RotateCcw, HitTarget::RotateCcw, false),
        (Icon::RotateCw, HitTarget::RotateCw, false),
        (Icon::FlipH, HitTarget::FlipH, g.flip_h),
        (Icon::FlipV, HitTarget::FlipV, g.flip_v),
    ]
    .into_iter()
    .enumerate()
    {
        ui.icon_button(
            Area::new(r.x + i as f32 * (w + 6.0), r.y, w, r.h),
            icon,
            target,
            on,
        );
    }
    f.heading(ui, "GUIDE");
    let items: Vec<_> = CropGuide::ALL
        .iter()
        .map(|&c| Segment::new(c.label(), HitTarget::CropGuide(c), st.crop_guide == c))
        .collect();
    f.grid(ui, 4, &items);
    ui.button(
        f.row(28.0, 8.0),
        "Reset Crop & Rotation",
        HitTarget::ResetCrop,
        false,
    );
    f.rule(ui);
    f.heading(ui, "PERSPECTIVE");
    f.sliders(ui, st, PerspectiveField::ALL.map(SliderId::Perspective));
    ui.button(
        f.row(28.0, 8.0),
        "Reset Perspective",
        HitTarget::ResetPerspective,
        false,
    );
    f.note(ui, "Enter applies, Esc puts the old crop back.");
}

fn light(ui: &mut Ui<'_, '_>, st: &DarkroomState, f: &mut Flow) {
    let curve = !st.recipe.curves.is_identity();
    let basic = st.recipe.light != Default::default();
    let tab =
        |l, t, m| Segment::new(l, HitTarget::LightSubTab(t), st.light_subtab == t).modified(m);
    let items = [
        tab("Basic", LightSubTab::Basic, basic),
        tab("Tone Curve", LightSubTab::Curve, curve),
    ];
    f.grid(ui, 2, &items);
    match st.light_subtab {
        LightSubTab::Basic => f.sliders(ui, st, SliderId::LIGHT_SLIDERS),
        LightSubTab::Curve => {
            let c = &st.recipe.curves;
            let seg = |l, m, on| {
                Segment::new(l, HitTarget::CurveMode(m), st.curve_mode == m).modified(on)
            };
            let changed = |ch| !ToneCurveParams::is_channel_identity(c.points(ch));
            let mut items = vec![seg(
                "Param",
                CurveMode::Parametric,
                !c.parametric.is_identity(),
            )];
            for (l, ch) in ["RGB", "R", "G", "B"].into_iter().zip(CurveChannel::ALL) {
                items.push(seg(l, CurveMode::Point(ch), changed(ch)));
            }
            f.grid(ui, 5, &items);
            curve_editor(ui, st, f);
            if st.curve_mode == CurveMode::Parametric {
                f.sliders(ui, st, SliderId::CURVE_PARAM_SLIDERS);
            }
        }
    }
}

/// Curve graph for the active channel or the selected mask, plus quick shapes.
fn curve_editor(ui: &mut Ui<'_, '_>, st: &DarkroomState, f: &mut Flow) {
    let pal = ui.pal;
    let card = f.row(196.0, 8.0);
    ui.card(card, 10.0, pal.surface, pal.line);
    let g = card.inset(CURVE_PAD);
    for i in 1..4 {
        let k = i as f32 / 4.0;
        ui.rect(Area::new(g.x + g.w * k, g.y, 1.0, g.h), pal.line);
        ui.rect(Area::new(g.x, g.y + g.h * k, g.w, 1.0), pal.line);
    }
    let at = |x: f32, y: f32| [g.x + x * g.w, g.bottom() - y * g.h];
    ui.line(at(0.0, 0.0), at(1.0, 1.0), pal.line_strong, 1.0);
    if let Some(frame) = &st.preview {
        let h = &frame.histogram;
        let peak = (h.peak_interior().max(1) as f32).sqrt();
        let mut pts: Vec<_> = (0..64)
            .map(|i| {
                let b = i * 4;
                let v = ((h.r[b] + h.g[b] + h.b[b]) as f32 / 3.0).sqrt() / peak;
                at(i as f32 / 63.0, v.min(1.0) * 0.72)
            })
            .collect();
        pts.push(at(1.0, 0.0));
        pts.push(at(0.0, 0.0));
        ui.polygon(&pts, with_alpha(pal.muted, 38));
    }
    let sample = |eval: &dyn Fn(f32) -> f32| -> Vec<[f32; 2]> {
        (0..=96)
            .map(|i| at(i as f32 / 96.0, eval(i as f32 / 96.0).clamp(0.0, 1.0)))
            .collect()
    };
    let curves = &st.recipe.curves;
    let mask = st.recipe_mask_curve();
    let tint = |ch| match ch {
        CurveChannel::Master => pal.text,
        CurveChannel::Red => CH_RED,
        CurveChannel::Green => CH_GREEN,
        CurveChannel::Blue => CH_BLUE,
    };
    if !mask {
        for ch in CurveChannel::ALL {
            let p = curves.points(ch);
            if st.curve_mode != CurveMode::Point(ch) && !ToneCurveParams::is_channel_identity(p) {
                let s = MonotoneSpline::new(p);
                let line = sample(&|x| s.eval(x));
                ui.polyline(&line, false, with_alpha(tint(ch), 90), 1.2);
            }
        }
    }
    ui.hit(card, HitTarget::CurveCanvas);
    if !mask && st.curve_mode == CurveMode::Parametric {
        let line = sample(&|x| curves.parametric.eval(x));
        ui.polyline(&line, false, pal.text, 2.0);
        for (i, k) in curves.parametric.splits.into_iter().enumerate() {
            let p = at(k, 0.0);
            let target = HitTarget::CurveSplit(i);
            let hot = ui.is_hovered(target);
            ui.rect(Area::new(p[0], g.y, 1.0, g.h), pal.line_strong);
            let c = if hot { pal.red } else { pal.lit };
            ui.polygon(
                &[[p[0], p[1] - 9.0], [p[0] - 5.0, p[1]], [p[0] + 5.0, p[1]]],
                c,
            );
            ui.hit(Area::new(p[0] - 9.0, p[1] - 16.0, 18.0, 24.0), target);
        }
    } else {
        let pts: Vec<CurvePoint> = st.curve_points().to_vec();
        let c = match st.curve_mode {
            CurveMode::Point(ch) if !mask => tint(ch),
            _ => pal.text,
        };
        let spline = MonotoneSpline::new(&pts);
        let line = sample(&|x| spline.eval(x));
        ui.polyline(&line, false, c, 2.0);
        for (i, p) in pts.iter().enumerate() {
            let q = at(p.x, p.y);
            let on = st.selected_curve_pt == Some(i);
            ui.dot(q[0], q[1], if on { 5.6 } else { 4.6 }, pal.surface);
            ui.dot(
                q[0],
                q[1],
                if on { 4.6 } else { 3.4 },
                if on { pal.red } else { c },
            );
        }
        let help = match st.selected_curve_pt.and_then(|i| pts.get(i)) {
            Some(p) => format!("In {:.0}  Out {:.0}", p.x * 255.0, p.y * 255.0),
            None => "Click adds a point, drag it out to remove it".to_string(),
        };
        f.note(ui, &help);
        let items = CurvePreset::ALL
            .map(|p| Segment::new(p.label(), HitTarget::CurvePreset(p), pts == p.points()));
        f.grid(ui, 2, &items);
    }
}

fn color(ui: &mut Ui<'_, '_>, st: &DarkroomState, f: &mut Flow) {
    let r = &st.recipe;
    f.heading(ui, "WHITE BALANCE");
    let current = WbPreset::ALL
        .into_iter()
        .find(|p| p.values() == Some((r.color.temp, r.color.tint)));
    let mut items: Vec<_> = WbPreset::ALL
        .iter()
        .map(|&p| Segment::new(p.label(), HitTarget::WbPreset(p), current == Some(p)))
        .collect();
    let picking = st.picker == Some(Picker::WhiteBalance);
    items.push(Segment::new(
        "Picker (W)",
        HitTarget::Pick(Picker::WhiteBalance),
        picking,
    ));
    f.grid(ui, 4, &items);
    f.sliders(ui, st, SliderId::COLOR_SLIDERS);
    f.rule(ui);

    let points = r.point_colors.iter().any(|p| !p.is_identity());
    let tab =
        |l, t, m| Segment::new(l, HitTarget::ColorSubTab(t), st.color_subtab == t).modified(m);
    let items = [
        tab("Color Mix", ColorSubTab::Mix, !r.hsl.is_identity()),
        tab("Point Color", ColorSubTab::Point, points),
        tab("Grading", ColorSubTab::Grading, !r.grading.is_identity()),
    ];
    f.grid(ui, 3, &items);
    match st.color_subtab {
        ColorSubTab::Mix => mixer(ui, st, f),
        ColorSubTab::Point => point_color(ui, st, f),
        ColorSubTab::Grading => grading(ui, st, f),
    }
}

fn mixer(ui: &mut Ui<'_, '_>, st: &DarkroomState, f: &mut Flow) {
    let pal = ui.pal;
    let r = f.row(28.0, 8.0);
    let step = r.w / 8.0;
    for (i, ch) in HslChannel::ALL.into_iter().enumerate() {
        let (cx, cy) = (r.x + step * (i as f32 + 0.5), r.cy());
        let [cr, cg, cb] = ch.swatch_rgb();
        let on = st.selected_hsl == ch;
        ui.dot(cx, cy, if on { 8.5 } else { 7.5 }, Rgba8::rgb(cr, cg, cb));
        if on {
            ui.ring(cx, cy, 11.5, pal.text, 1.6);
        }
        if st.recipe.hsl.bands[ch.index()] != Default::default() {
            ui.dot(cx, r.bottom() + 1.0, 1.8, pal.red);
        }
        ui.hit(
            Area::new(cx - step * 0.5, r.y, step, r.h),
            HitTarget::HslChannel(ch),
        );
    }
    let title = format!("{} channel", st.selected_hsl.label());
    f.note(ui, &title);
    f.sliders(ui, st, SliderId::hsl_sliders(st.selected_hsl));
    f.heading(ui, "ADJUST BY DRAGGING ON THE PHOTO");
    let items = TatMode::ALL.map(|m| Segment::new(m.label(), HitTarget::Tat(m), st.tat == Some(m)));
    f.grid(ui, 3, &items);
    ui.toggle(
        f.row(22.0, 6.0),
        "Black & white mix",
        st.recipe.hsl.bw_mix,
        HitTarget::HslBwToggle,
    );
}

fn point_color(ui: &mut Ui<'_, '_>, st: &DarkroomState, f: &mut Flow) {
    let pal = ui.pal;
    let list = &st.recipe.point_colors;
    let r = f.row(30.0, 10.0);
    for (i, p) in list.iter().enumerate() {
        let (cx, cy) = (r.x + 14.0 + i as f32 * 30.0, r.cy());
        ui.dot(cx, cy, 10.0, swatch(p.lab));
        if st.selected_point == i {
            ui.ring(cx, cy, 13.0, pal.text, 1.6);
        }
        ui.hit(
            Area::new(cx - 14.0, r.y, 28.0, r.h),
            HitTarget::PointSwatch(i),
        );
    }
    if list.len() < PointColor::MAX {
        let x = r.x + list.len() as f32 * 30.0 + 2.0;
        let picking = st.picker == Some(Picker::PointColor);
        let a = Area::new(x, r.y + 2.0, 26.0, 26.0);
        ui.icon_button(
            a,
            Icon::Dropper,
            HitTarget::Pick(Picker::PointColor),
            picking,
        );
    }
    if list.is_empty() {
        f.note(ui, "Pick a color in the photo, then shift only that color.");
        return;
    }
    let i = st.selected_point;
    f.sliders(ui, st, PointField::ALL.map(|p| SliderId::Point(i as u8, p)));
    ui.button(
        f.row(28.0, 6.0),
        "Remove This Color",
        HitTarget::PointDelete(i),
        true,
    );
}

fn grading(ui: &mut Ui<'_, '_>, st: &DarkroomState, f: &mut Flow) {
    let g = &st.recipe.grading;
    let view = |l, m| Segment::new(l, HitTarget::GradingView(m), st.grading_view == m);
    let mut items = vec![view("3-Way", GradingViewMode::ThreeWay)];
    for (l, k) in ["Shadow", "Mid", "High", "Global"]
        .into_iter()
        .zip(GradingWheelKind::ALL)
    {
        items.push(view(l, GradingViewMode::Single(k)).modified(!g.wheel(k).is_identity()));
    }
    f.grid(ui, 5, &items);
    match st.grading_view {
        GradingViewMode::ThreeWay => {
            let r = f.row(100.0, 4.0);
            let w = r.w / 3.0;
            for (i, k) in GradingWheelKind::THREE_WAY.into_iter().enumerate() {
                wheel(ui, st, k, r.x + w * (i as f32 + 0.5), r.y + 40.0, 38.0);
            }
            f.sliders(
                ui,
                st,
                GradingWheelKind::THREE_WAY.map(SliderId::GradingLum),
            );
        }
        GradingViewMode::Single(k) => {
            let r = f.row(184.0, 6.0);
            wheel(ui, st, k, r.cx(), r.y + 82.0, 78.0);
            f.sliders(ui, st, [SliderId::GradingLum(k)]);
        }
    }
    f.sliders(
        ui,
        st,
        [SliderId::GradingBlending, SliderId::GradingBalance],
    );
    f.note(ui, "Shift keeps the hue, Ctrl keeps the saturation.");
}

fn wheel(ui: &mut Ui<'_, '_>, st: &DarkroomState, k: GradingWheelKind, cx: f32, cy: f32, r: f32) {
    let pal = ui.pal;
    let v = st.recipe.grading.wheel(k);
    ui.color_disc(cx, cy, r);
    let target = HitTarget::GradingWheel(k);
    let edge = if ui.is_hovered(target) {
        pal.text
    } else {
        pal.line_strong
    };
    ui.ring(cx, cy, r, edge, 1.0);
    let (s, c) = v.hue.to_radians().sin_cos();
    let d = v.sat / 100.0 * r;
    let p = [cx + c * d, cy - s * d];
    ui.line([cx, cy], p, with_alpha(pal.text, 150), 1.0);
    ui.dot(p[0], p[1], 5.6, Rgba8::rgba(0, 0, 0, 120));
    ui.dot(p[0], p[1], 4.4, crate::paint::WHITE);
    let label = if r > 60.0 {
        format!("{}   {:.0}° / {:.0}", k.label(), v.hue, v.sat)
    } else {
        k.label().to_string()
    };
    ui.label_center(
        &label,
        cx,
        cy + r + 15.0,
        FontWeight::Medium,
        10.3,
        pal.muted,
    );
    ui.hit(Area::new(cx - r, cy - r, r * 2.0, r * 2.0), target);
}

fn lut(ui: &mut Ui<'_, '_>, st: &DarkroomState, f: &mut Flow) {
    let pal = ui.pal;
    let l = &st.recipe.lut;
    f.heading(ui, "ACTIVE LUT");
    let card = f.row(34.0, 8.0);
    ui.card(card, 9.0, pal.surface, pal.line);
    let missing = l.name.is_some() && st.active_lut.is_none();
    let name = l.name.as_deref().unwrap_or("None");
    let c = if missing { pal.amber } else { pal.text };
    let at = (card.x + 11.0, card.cy() + 4.0);
    ui.label_fit(name, at, card.w - 96.0, FontWeight::Medium, 11.3, c);
    if missing {
        ui.label_right(
            "File missing",
            card.right() - 11.0,
            at.1,
            FontWeight::Regular,
            10.3,
            c,
        );
    } else if l.name.is_some() {
        let a = Area::new(card.right() - 28.0, card.y + 6.0, 22.0, 22.0);
        ui.delete_button(a, HitTarget::LutNone);
    }
    if l.name.is_some() {
        f.sliders(ui, st, [SliderId::LutIntensity]);
        f.heading(ui, "APPLY");
        let seg = |t, p| Segment::new(t, HitTarget::LutPlacement(p), l.placement == p);
        let items = [
            seg("Before edits", LutPlacement::Profile),
            seg("After edits", LutPlacement::Look),
        ];
        f.grid(ui, 2, &items);
    }
    f.heading(ui, "BUILT-IN FILM LOOKS");
    let items = BuiltinLut::ALL.map(|k| {
        let on = l.path.as_deref().and_then(|p| p.strip_prefix("builtin:")) == Some(k.label());
        Segment::new(k.label(), HitTarget::LutBuiltin(k), on)
    });
    f.grid(ui, 2, &items);
    ui.button(
        f.row(32.0, 6.0),
        "Load .cube File…",
        HitTarget::LutLoadCube,
        false,
    );
    ui.button(
        f.row(32.0, 6.0),
        "Save Current Look as .cube…",
        HitTarget::LutBakeCube,
        false,
    );
    f.note(ui, "Crop, masks, and texture are not part of a LUT.");
}

fn effects(ui: &mut Ui<'_, '_>, st: &DarkroomState, f: &mut Flow) {
    f.heading(ui, "PRESENCE");
    f.sliders(
        ui,
        st,
        [SliderId::Texture, SliderId::Clarity, SliderId::Dehaze],
    );
    f.rule(ui);
    f.heading(ui, "VIGNETTE");
    f.sliders(ui, st, SliderId::VIGNETTE_SLIDERS);
    f.rule(ui);
    f.heading(ui, "GRAIN");
    f.sliders(ui, st, SliderId::GRAIN_SLIDERS);
}

fn detail(ui: &mut Ui<'_, '_>, st: &DarkroomState, f: &mut Flow) {
    let all = DetailField::ALL.map(SliderId::Detail);
    f.heading(ui, "SHARPENING");
    f.sliders(ui, st, all[..4].iter().copied());
    f.note(ui, "Hold Alt while dragging Masking to see the mask.");
    f.rule(ui);
    f.heading(ui, "NOISE REDUCTION");
    f.sliders(ui, st, all[4..7].iter().copied());
    f.rule(ui);
    f.heading(ui, "COLOR NOISE");
    f.sliders(ui, st, all[7..].iter().copied());
    f.note(ui, "Zoom to 100% to judge detail (Z).");
}

fn optics(ui: &mut Ui<'_, '_>, st: &DarkroomState, f: &mut Flow) {
    use OpticsField as O;
    f.heading(ui, "CHROMATIC ABERRATION");
    ui.button(
        f.row(30.0, 10.0),
        "Remove Automatically",
        HitTarget::AutoCa,
        false,
    );
    f.sliders(ui, st, [O::CaRed, O::CaBlue].map(SliderId::Optics));
    f.heading(ui, "DEFRINGE");
    f.sliders(
        ui,
        st,
        [O::DefringePurple, O::DefringeGreen].map(SliderId::Optics),
    );
    f.rule(ui);
    f.heading(ui, "LENS");
    let lens = [O::Distortion, O::Vignette, O::VignetteMidpoint];
    f.sliders(ui, st, lens.map(SliderId::Optics));
}

const fn kind_icon(kind: MaskKind) -> Icon {
    match kind {
        MaskKind::Linear => Icon::Linear,
        MaskKind::Radial => Icon::Radial,
        MaskKind::Brush => Icon::Brush,
        MaskKind::Luma => Icon::Luma,
        MaskKind::Color => Icon::Palette,
    }
}

fn kind_buttons(ui: &mut Ui<'_, '_>, f: &mut Flow, target: impl Fn(MaskKind) -> HitTarget) {
    let pal = ui.pal;
    let r = f.row(46.0, 10.0);
    let w = (r.w - 20.0) / 5.0;
    for (i, k) in MaskKind::ALL.into_iter().enumerate() {
        let a = Area::new(r.x + i as f32 * (w + 5.0), r.y, w, r.h);
        let t = target(k);
        let hov = ui.is_hovered(t);
        ui.card(
            a,
            8.0,
            if hov { pal.surface_2 } else { pal.surface },
            pal.line,
        );
        ui.icon(kind_icon(k), a.cx() - 8.0, a.y + 7.0, 16.0, pal.text);
        let label = if k == MaskKind::Luma {
            "Luma"
        } else {
            k.label()
        };
        ui.label_center(
            label,
            a.cx(),
            a.bottom() - 7.0,
            FontWeight::Medium,
            9.6,
            pal.muted,
        );
        ui.hit(a, t);
    }
}

fn masking(ui: &mut Ui<'_, '_>, st: &DarkroomState, f: &mut Flow) {
    let pal = ui.pal;
    f.heading(ui, "NEW MASK");
    kind_buttons(ui, f, HitTarget::MaskAdd);
    if st.recipe.masks.is_empty() {
        f.note(ui, "Masks limit edits to part of the photo.");
        return;
    }
    for (i, m) in st.recipe.masks.iter().enumerate() {
        let on = st.selected_mask == Some(i);
        let row = f.row(30.0, 5.0);
        let border = if on { pal.lit } else { pal.line };
        ui.card(
            row,
            8.0,
            if on { pal.surface_2 } else { pal.surface },
            border,
        );
        ui.hit(row, HitTarget::MaskSelect(i));
        let eye = if m.enabled { Icon::Eye } else { Icon::EyeOff };
        let ink = if m.enabled { pal.text } else { pal.muted };
        ui.icon(eye, row.x + 8.0, row.y + 7.5, 15.0, ink);
        ui.hit(
            Area::new(row.x, row.y, 30.0, row.h),
            HitTarget::MaskVisible(i),
        );
        let name = Area::new(row.x + 32.0, row.y + 3.0, row.w - 122.0, row.h - 6.0);
        if st
            .text_edit
            .as_ref()
            .is_some_and(|e| e.target == TextTarget::MaskName(i))
        {
            ui.field(name, &m.name, st, TextTarget::MaskName(i));
        } else {
            let at = (name.x + 2.0, row.cy() + 4.0);
            ui.label_fit(&m.name, at, name.w - 6.0, FontWeight::Medium, 11.0, ink);
        }
        let mut x = row.right() - 26.0;
        ui.delete_button(
            Area::new(x, row.y + 5.0, 20.0, 20.0),
            HitTarget::MaskDelete(i),
        );
        for (icon, t, lit) in [
            (Icon::Versions, HitTarget::MaskDuplicate(i), false),
            (Icon::Invert, HitTarget::MaskInvert(i), m.invert),
        ] {
            x -= 25.0;
            let a = Area::new(x, row.y + 4.0, 22.0, 22.0);
            let c = if lit || ui.is_hovered(t) {
                pal.text
            } else {
                pal.muted
            };
            if lit {
                ui.fill(a, 6.0, pal.line_strong);
            }
            ui.icon(icon, a.x + 4.0, a.y + 4.0, 14.0, c);
            ui.hit(a, t);
        }
    }
    let Some((mi, m)) = st
        .selected_mask
        .and_then(|i| Some((i, st.recipe.masks.get(i)?)))
    else {
        return;
    };
    f.y += 4.0;
    ui.toggle(
        f.row(22.0, 8.0),
        "Show red overlay (O)",
        st.show_overlay,
        HitTarget::MaskOverlay,
    );
    f.rule(ui);
    f.heading(ui, "MADE OF");
    for (ci, c) in m.components.iter().enumerate() {
        let on = st.selected_component == ci;
        let row = f.row(26.0, 4.0);
        ui.fill(row, 7.0, if on { pal.surface_2 } else { pal.surface });
        ui.hit(row, HitTarget::ComponentSelect(ci));
        if on {
            ui.fill(
                Area::new(row.x, row.y + 6.0, 2.5, row.h - 12.0),
                1.2,
                pal.red,
            );
        }
        let op = Area::new(row.x + 7.0, row.y + 4.0, 18.0, 18.0);
        let hov = ui.is_hovered(HitTarget::ComponentOp(ci));
        ui.fill(op, 5.0, if hov { pal.line_strong } else { pal.panel });
        let sign = op_symbol(c.op);
        ui.label_center(
            sign,
            op.cx(),
            op.cy() + 4.0,
            FontWeight::SemiBold,
            11.5,
            pal.text,
        );
        ui.hit(op, HitTarget::ComponentOp(ci));
        ui.icon(
            kind_icon(c.shape.kind()),
            row.x + 32.0,
            row.y + 6.0,
            14.0,
            pal.text,
        );
        let label = c.shape.kind().label();
        ui.label(
            label,
            row.x + 52.0,
            row.cy() + 4.0,
            FontWeight::Medium,
            10.8,
            pal.text,
        );
        let a = Area::new(row.right() - 23.0, row.y + 4.0, 18.0, 18.0);
        ui.delete_button(a, HitTarget::ComponentDelete(ci));
        let inv = Area::new(a.x - 23.0, a.y, 18.0, 18.0);
        if c.invert {
            ui.fill(inv, 5.0, pal.line_strong);
        }
        let ink = if c.invert { pal.text } else { pal.muted };
        ui.icon(Icon::Invert, inv.x + 3.0, inv.y + 3.0, 12.0, ink);
        ui.hit(inv, HitTarget::ComponentInvert(ci));
    }
    f.y += 3.0;
    let items =
        MaskOp::ALL.map(|o| Segment::new(o.label(), HitTarget::MaskOpFor(o), st.mask_op == o));
    f.grid(ui, 3, &items);
    kind_buttons(ui, f, HitTarget::MaskComponentAdd);
    shape_controls(ui, st, f, mi);
    f.rule(ui);
    local_adjustments(ui, st, f, mi);
}

fn shape_controls(ui: &mut Ui<'_, '_>, st: &DarkroomState, f: &mut Flow, mi: usize) {
    let shape = |s| SliderId::Shape(mi as u8, st.selected_component as u8, s);
    match st.active_shape() {
        Some(MaskShape::Radial { .. }) => f.sliders(ui, st, [shape(ShapeField::Feather)]),
        Some(MaskShape::Brush { .. }) => {
            let items = [
                Segment::new("Paint", HitTarget::BrushErase(false), !st.brush_erase),
                Segment::new("Erase (Alt)", HitTarget::BrushErase(true), st.brush_erase),
            ];
            f.grid(ui, 2, &items);
            use ToolField as T;
            let ids = [T::BrushSize, T::BrushFeather, T::BrushFlow];
            f.sliders(ui, st, ids.map(SliderId::Tool));
        }
        Some(MaskShape::LumaRange { .. }) => {
            use ShapeField as S;
            f.sliders(ui, st, [S::LumaLo, S::LumaHi, S::LumaFalloff].map(shape));
            let on = st.picker == Some(Picker::MaskLuma);
            let items = [Segment::new(
                "Pick from Photo",
                HitTarget::Pick(Picker::MaskLuma),
                on,
            )];
            f.grid(ui, 1, &items);
        }
        Some(MaskShape::ColorRange { lab, .. }) => {
            let r = f.row(26.0, 10.0);
            ui.dot(r.x + 13.0, r.cy(), 11.0, swatch(*lab));
            let on = st.picker == Some(Picker::MaskColor);
            let a = Area::new(r.x + 34.0, r.y, r.w - 34.0, r.h);
            ui.pill(
                a,
                &Segment::new("Pick from Photo", HitTarget::Pick(Picker::MaskColor), on),
            );
            f.sliders(ui, st, [shape(ShapeField::ColorRange)]);
        }
        _ => {}
    }
}

fn local_adjustments(ui: &mut Ui<'_, '_>, st: &DarkroomState, f: &mut Flow, mi: usize) {
    use LocalField as L;
    let m = &st.recipe.masks[mi];
    let all = L::ALL.map(|l| SliderId::Local(mi as u8, l));
    let (light, color, fx) = (&all[..6], &all[6..10], &all[10..]);
    let used = |ids: &[SliderId]| ids.iter().any(|i| st.slider_value(*i) != i.spec().default);
    let tab =
        |l, t, on| Segment::new(l, HitTarget::MaskSubTab(t), st.mask_subtab == t).modified(on);
    let items = [
        tab("Light", MaskSubTab::Light, used(light)),
        tab("Color", MaskSubTab::Color, used(color)),
        tab("Effects", MaskSubTab::Effects, used(fx)),
        tab("Curve", MaskSubTab::Curve, m.has_curve()),
    ];
    f.grid(ui, 4, &items);
    match st.mask_subtab {
        MaskSubTab::Light => f.sliders(ui, st, light.iter().copied()),
        MaskSubTab::Color => f.sliders(ui, st, color.iter().copied()),
        MaskSubTab::Effects => f.sliders(ui, st, fx.iter().copied()),
        MaskSubTab::Curve => curve_editor(ui, st, f),
    }
}

fn healing(ui: &mut Ui<'_, '_>, st: &DarkroomState, f: &mut Flow) {
    let sel = st.selected_heal;
    let clone = sel.map_or(st.heal_clone, |i| st.recipe.heals[i].clone_mode);
    let items = [
        Segment::new("Heal", HitTarget::HealMode(false), !clone),
        Segment::new("Clone", HitTarget::HealMode(true), clone),
    ];
    f.grid(ui, 2, &items);
    match sel {
        Some(i) => {
            f.heading(ui, "SELECTED SPOT");
            f.sliders(ui, st, HealField::ALL.map(|h| SliderId::Heal(i as u8, h)));
            ui.button(f.row(30.0, 8.0), "Delete Spot", HitTarget::HealDelete, true);
            f.note(ui, "Drag either circle to move it.");
        }
        None => {
            use ToolField as T;
            let ids = [T::HealSize, T::HealFeather, T::HealOpacity];
            f.sliders(ui, st, ids.map(SliderId::Tool));
            f.note(
                ui,
                "Click or paint over a blemish. [ and ] change the size.",
            );
        }
    }
    let n = st.recipe.heals.len();
    if n > 0 {
        f.rule(ui);
        f.note(
            ui,
            &format!("{n} {}", if n == 1 { "spot" } else { "spots" }),
        );
        ui.button(
            f.row(30.0, 8.0),
            "Delete All Spots",
            HitTarget::HealClear,
            true,
        );
    }
}

fn presets(ui: &mut Ui<'_, '_>, st: &DarkroomState, f: &mut Flow) {
    let pal = ui.pal;
    let (a, b) = f.pair(30.0, 8.0);
    ui.button(a, "Copy Settings", HitTarget::CopySettings, false);
    let paste = if st.clipboard_recipe.is_some() {
        "Paste Settings"
    } else {
        "Nothing Copied"
    };
    ui.button(b, paste, HitTarget::PasteSettings, false);
    f.heading(ui, "INCLUDE WHEN PASTING OR SAVING");
    let items = CopyMaskField::ALL
        .map(|c| Segment::new(c.label(), HitTarget::CopyMaskToggle(c), c.get(st.copy_mask)));
    f.grid(ui, 4, &items);
    f.rule(ui);

    let n = st.builtin_presets.len();
    for user in [false, true] {
        let count = if user { st.user_presets.len() } else { n };
        if user {
            f.heading(ui, "YOUR PRESETS");
            if count == 0 {
                f.note(ui, "Save a look below to reuse it on other photos.");
            }
        } else {
            f.heading(ui, "STARTER PRESETS");
        }
        for start in (0..count).step_by(2) {
            let (l, r) = f.pair(96.0, 7.0);
            for (i, cell) in [(start, l), (start + 1, r)] {
                if i < count {
                    preset_card(ui, st, cell, user, i, if user { n + i } else { i });
                }
            }
        }
        f.y += 5.0;
    }
    ui.button(
        f.row(32.0, 6.0),
        "Save Current Look as Preset",
        HitTarget::SaveUserPreset,
        false,
    );
    ui.label(
        "Point at a preset to preview it on the photo.",
        f.x,
        f.y + 9.0,
        FontWeight::Regular,
        10.3,
        pal.muted,
    );
    f.y += 16.0;
}

fn preset_card(
    ui: &mut Ui<'_, '_>,
    st: &DarkroomState,
    a: Area,
    user: bool,
    index: usize,
    thumb: usize,
) {
    let pal = ui.pal;
    let Some(p) = st.preset_at(user, index) else {
        return;
    };
    let target = if user {
        HitTarget::ApplyUserPreset(index)
    } else {
        HitTarget::ApplyBuiltinPreset(index)
    };
    let on = st.active_preset_id.as_ref() == Some(&p.id);
    let border = match (on, ui.is_hovered(target)) {
        (true, _) => pal.lit,
        (_, true) => pal.line_strong,
        _ => pal.line,
    };
    ui.card(a, 9.0, pal.surface, border);
    ui.hit(a, target);
    let pic = Area::new(a.x + 4.0, a.y + 4.0, a.w - 8.0, 64.0);
    let clip = ui.clip.map_or(pic, |c| pic.intersect(c));
    let [r, g, b] = p.swatch_rgb;
    if let Some(t) = st.preset_thumbs.get(thumb) {
        cover(ui, &t.rgb, t.width, t.height, pic, clip);
    } else {
        ui.rect(clip, with_alpha(Rgba8::rgb(r, g, b), 60));
    }
    if user {
        let name = Area::new(a.x + 3.0, a.bottom() - 25.0, a.w - 30.0, 22.0);
        ui.field(name, &p.name, st, TextTarget::PresetName(index));
        let del = Area::new(a.right() - 24.0, a.bottom() - 23.0, 18.0, 18.0);
        ui.delete_button(del, HitTarget::DeleteUserPreset(index));
    } else {
        ui.dot(a.x + 11.0, a.bottom() - 14.0, 3.0, Rgba8::rgb(r, g, b));
        let at = (a.x + 20.0, a.bottom() - 10.0);
        ui.label_fit(&p.name, at, a.w - 26.0, FontWeight::Medium, 10.8, pal.text);
    }
}

/// Scales a bitmap to fill `dst`, cropping the overhang.
pub fn cover(ui: &mut Ui<'_, '_>, rgb: &[u8], w: u32, h: u32, dst: Area, clip: Area) {
    let k = (dst.w / w as f32).max(dst.h / h as f32);
    let (iw, ih) = (w as f32 * k, h as f32 * k);
    let full = Area::new(dst.cx() - iw * 0.5, dst.cy() - ih * 0.5, iw, ih);
    let s = ui.s;
    let scale = |a: Area| Area::new(a.x * s, a.y * s, a.w * s, a.h * s);
    let bmp = Bitmap {
        data: rgb,
        width: w,
        height: h,
        channels: 3,
    };
    blit(ui.pm, &bmp, scale(full), scale(clip.intersect(dst)));
}

fn versions(ui: &mut Ui<'_, '_>, st: &DarkroomState, f: &mut Flow) {
    let pal = ui.pal;
    ui.button(
        f.row(32.0, 10.0),
        "Save Version",
        HitTarget::SaveVersionSnapshot,
        false,
    );
    let row = |ui: &mut Ui<'_, '_>, a: Area, target, on: bool| {
        let hov = ui.is_hovered(target);
        let border = if on { pal.lit } else { pal.line };
        ui.card(
            a,
            8.0,
            if hov { pal.surface_2 } else { pal.surface },
            border,
        );
        ui.hit(a, target);
    };
    let a = f.row(40.0, 6.0);
    row(
        ui,
        a,
        HitTarget::RestoreOriginalVersion,
        st.recipe == EditRecipe::default(),
    );
    ui.label(
        "Original",
        a.x + 11.0,
        a.y + 17.0,
        FontWeight::Medium,
        11.3,
        pal.text,
    );
    ui.label(
        "No edits",
        a.x + 11.0,
        a.y + 31.0,
        FontWeight::Regular,
        9.8,
        pal.muted,
    );
    for (i, v) in st.versions.iter().enumerate().rev() {
        let a = f.row(46.0, 6.0);
        row(ui, a, HitTarget::RestoreVersion(i), st.recipe == v.recipe);
        let name = Area::new(a.x + 3.0, a.y + 3.0, a.w - 40.0, 22.0);
        ui.field(name, &v.name, st, TextTarget::VersionName(i));
        let text = v.recipe.modified_summary();
        let at = (a.x + 12.0, a.y + 37.0);
        ui.label_fit(&text, at, a.w - 50.0, FontWeight::Regular, 9.8, pal.muted);
        let del = Area::new(a.right() - 28.0, a.y + 12.0, 21.0, 21.0);
        ui.delete_button(del, HitTarget::DeleteVersion(i));
    }
    f.rule(ui);
    f.heading(ui, "WHERE EDITS ARE SAVED");
    let side = st.config.storage == StoragePolicy::Sidecar;
    ui.toggle(
        f.row(22.0, 4.0),
        "Next to the photo",
        side,
        HitTarget::SidecarToggle,
    );
    f.note(
        ui,
        if side {
            "A small .enki.json file beside each photo."
        } else {
            "In Enki's own folder. Photo folders stay clean."
        },
    );
    f.y += 8.0;
    f.heading(ui, "XMP");
    let (a, b) = f.pair(30.0, 6.0);
    ui.button(a, "Import XMP…", HitTarget::ImportXmp, false);
    ui.button(b, "Export XMP…", HitTarget::ExportXmp, false);
    f.note(ui, "Exchanges the shared sliders with Lightroom.");
}
