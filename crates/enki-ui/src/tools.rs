//! On-canvas tools: crop frame, mask handles, brush, healing, samplers, and targeted adjustment.

use enki_core::color::{
    hue_band_weight, linear_srgb_to_oklab, oklab_to_oklch, solve_white_balance,
};
use enki_core::local::{
    BrushStroke, HealSpot, Mask, MaskComponent, MaskKind, MaskOp, MaskShape, PointColor,
};
use enki_core::recipe::{CropHandle, CropRect, EditRecipe, HslChannel};
use enki_core::slider::{HealField, SliderId, ToolField, size_to_radius};
use enki_engine::{
    ViewMap, estimate_ca, eval_global_tone_color_linear, sample_linear, suggest_offset,
};

use crate::ToolCategory;
use crate::state::{ActiveDrag, CursorKind, DarkroomState, HostAction, Picker};

/// Grabbable part of a gradient mask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaskHandle {
    Move,
    From,
    To,
    /// Radial width and height handles.
    RadiusX,
    RadiusY,
    Rotate,
    /// First drag of a new gradient.
    Place,
}

/// What a targeted-adjustment drag changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TatMode {
    Hue,
    Sat,
    Lum,
}

impl TatMode {
    pub const ALL: [Self; 3] = [Self::Hue, Self::Sat, Self::Lum];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Hue => "Hue",
            Self::Sat => "Sat",
            Self::Lum => "Lum",
        }
    }
}

const GRAB: f32 = 11.0;
pub const ROTATE_ARM: f32 = 26.0;

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn sub(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn add(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] + b[0], a[1] + b[1]]
}

fn rotate(v: [f32; 2], deg: f32) -> [f32; 2] {
    let (s, c) = deg.to_radians().sin_cos();
    [v[0] * c - v[1] * s, v[0] * s + v[1] * c]
}

impl DarkroomState {
    // --- Coordinates ---

    pub fn uv_at(&self, p: [f32; 2]) -> [f32; 2] {
        let a = self.image_area;
        [(p[0] - a.x) / a.w.max(1.0), (p[1] - a.y) / a.h.max(1.0)]
    }

    pub fn screen_of(&self, map: &ViewMap, src: [f32; 2]) -> [f32; 2] {
        let uv = map.from_source(src);
        let a = self.image_area;
        [a.x + uv[0] * a.w, a.y + uv[1] * a.h]
    }

    pub fn source_at(&self, p: [f32; 2]) -> Option<[f32; 2]> {
        Some(self.view_map()?.to_source(self.uv_at(p)))
    }

    fn on_image(&self, p: [f32; 2]) -> bool {
        self.image_area.contains(p[0], p[1])
    }

    /// Screen outline of a source-space circle, exact under any lens or perspective warp.
    pub fn circle_outline(&self, map: &ViewMap, c: [f32; 2], r: f32) -> Vec<[f32; 2]> {
        self.ellipse_outline(map, c, [r, r], 0.0)
    }

    pub fn ellipse_outline(
        &self,
        map: &ViewMap,
        c: [f32; 2],
        r: [f32; 2],
        deg: f32,
    ) -> Vec<[f32; 2]> {
        (0..48)
            .map(|i| {
                let (s, co) = (i as f32 / 48.0 * std::f32::consts::TAU).sin_cos();
                self.screen_of(map, add(c, rotate([r[0] * co, r[1] * s], deg)))
            })
            .collect()
    }

    pub fn tool(&self, f: ToolField) -> f32 {
        self.tool_values[f as usize]
    }

    // --- Crop ---

    pub fn enter_tool(&mut self, tool: ToolCategory) {
        if self.active_tool == tool {
            return;
        }
        self.finish_drag();
        self.text_edit = None;
        self.picker = None;
        self.tat = None;
        self.place_pending = false;
        self.peek = None;
        self.crop_before = (tool == ToolCategory::Crop).then_some(self.recipe.geometry);
        self.active_tool = tool;
        self.inspector_scroll = 0.0;
        self.viewport.reset_fit();
        self.invalidate(false);
    }

    /// `Esc` in the crop tool: put the geometry back as it was on entry.
    pub fn cancel_crop(&mut self) {
        if let Some(before) = self.crop_before.take() {
            self.edit(|r| r.geometry = before);
        }
        self.enter_tool(ToolCategory::Light);
    }

    pub fn crop_screen(&self) -> crate::paint::Area {
        let (c, a) = (self.recipe.geometry.crop, self.image_area);
        crate::paint::Area::new(a.x + c.x * a.w, a.y + c.y * a.h, c.w * a.w, c.h * a.h)
    }

    fn crop_handle_at(&self, p: [f32; 2]) -> Option<CropHandle> {
        let r = self.crop_screen();
        let at = |h: CropHandle| {
            let k = |v: i8| (v as f32 + 1.0) * 0.5;
            [r.x + r.w * k(h.x), r.y + r.h * k(h.y)]
        };
        for h in CropHandle::EDGES {
            let q = at(h);
            let near = match (h.x, h.y) {
                (0, _) => (p[1] - q[1]).abs() < GRAB && p[0] > r.x && p[0] < r.right(),
                (_, 0) => (p[0] - q[0]).abs() < GRAB && p[1] > r.y && p[1] < r.bottom(),
                _ => dist(p, q) < GRAB * 1.5,
            };
            if near {
                return Some(h);
            }
        }
        r.contains(p[0], p[1]).then_some(CropHandle::MOVE)
    }

    fn crop_down(&mut self, p: [f32; 2]) {
        self.history.begin_transaction(&self.recipe);
        self.drag = Some(match self.crop_handle_at(p) {
            Some(handle) => ActiveDrag::Crop {
                handle,
                start: self.uv_at(p),
                rect: self.recipe.geometry.crop,
            },
            None => {
                let r = self.crop_screen();
                ActiveDrag::Rotate {
                    start_angle: (p[1] - r.cy()).atan2(p[0] - r.cx()),
                    start_deg: self.recipe.geometry.straighten_deg,
                }
            }
        });
    }

    // --- Masks ---

    pub fn add_mask(&mut self, kind: MaskKind) {
        let Some(shape) = self.new_shape(kind) else {
            return;
        };
        let n = 1 + self
            .recipe
            .masks
            .iter()
            .filter_map(|m| m.name.strip_prefix("Mask ")?.parse::<usize>().ok())
            .max()
            .unwrap_or(0);
        if self.recipe.masks.len() >= u8::MAX as usize {
            self.set_toast("This photo already has 255 masks");
            return;
        }
        self.edit(|r| r.masks.push(Mask::new(format!("Mask {n}"), shape)));
        self.selected_mask = Some(self.recipe.masks.len() - 1);
        self.selected_component = 0;
        self.after_component_added(kind);
    }

    pub fn add_component(&mut self, kind: MaskKind) {
        let (Some(i), Some(shape)) = (self.selected_mask, self.new_shape(kind)) else {
            return;
        };
        let op = self.mask_op;
        self.edit(|r| {
            r.masks[i].components.push(MaskComponent {
                op,
                invert: false,
                shape,
            });
        });
        self.selected_component = self.recipe.masks[i].components.len() - 1;
        self.after_component_added(kind);
    }

    fn new_shape(&self, kind: MaskKind) -> Option<MaskShape> {
        Some(kind.default_shape(self.view_map()?.source_extent()))
    }

    fn after_component_added(&mut self, kind: MaskKind) {
        self.show_overlay = true;
        self.place_pending = matches!(kind, MaskKind::Linear | MaskKind::Radial);
        self.brush_erase = false;
        self.picker = (kind == MaskKind::Color).then_some(Picker::MaskColor);
        self.invalidate(false);
    }

    pub fn active_shape(&self) -> Option<&MaskShape> {
        let m = self.recipe.masks.get(self.selected_mask?)?;
        Some(&m.components.get(self.selected_component)?.shape)
    }

    fn active_shape_mut(&mut self) -> Option<&mut MaskShape> {
        let m = self.recipe.masks.get_mut(self.selected_mask?)?;
        Some(&mut m.components.get_mut(self.selected_component)?.shape)
    }

    /// Draggable points of the selected gradient, in screen space.
    pub fn mask_handles(&self, map: &ViewMap) -> Vec<(MaskHandle, [f32; 2])> {
        match self.active_shape() {
            Some(MaskShape::Linear { from, to }) => {
                let mid = [(from[0] + to[0]) * 0.5, (from[1] + to[1]) * 0.5];
                vec![
                    (MaskHandle::From, self.screen_of(map, *from)),
                    (MaskHandle::To, self.screen_of(map, *to)),
                    (MaskHandle::Move, self.screen_of(map, mid)),
                ]
            }
            Some(MaskShape::Radial {
                center,
                radius,
                angle_deg,
                ..
            }) => {
                let at = |v: [f32; 2]| self.screen_of(map, add(*center, rotate(v, *angle_deg)));
                let edge = at([radius[0], 0.0]);
                let mid = self.screen_of(map, *center);
                let k = 1.0 + ROTATE_ARM / dist(edge, mid).max(1.0);
                let arm = [
                    mid[0] + (edge[0] - mid[0]) * k,
                    mid[1] + (edge[1] - mid[1]) * k,
                ];
                vec![
                    (MaskHandle::Move, mid),
                    (MaskHandle::RadiusX, edge),
                    (MaskHandle::RadiusX, at([-radius[0], 0.0])),
                    (MaskHandle::RadiusY, at([0.0, radius[1]])),
                    (MaskHandle::RadiusY, at([0.0, -radius[1]])),
                    (MaskHandle::Rotate, arm),
                ]
            }
            _ => Vec::new(),
        }
    }

    fn mask_handle_at(&self, p: [f32; 2]) -> Option<MaskHandle> {
        let map = self.view_map()?;
        self.mask_handles(&map)
            .into_iter()
            .map(|(h, q)| (h, dist(p, q)))
            .filter(|(_, d)| *d < GRAB)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(h, _)| h)
    }

    fn mask_down(&mut self, p: [f32; 2]) -> bool {
        let (Some(src), Some(shape)) = (self.source_at(p), self.active_shape().cloned()) else {
            return false;
        };
        if let MaskShape::Brush { .. } = shape {
            if !self.on_image(p) {
                return false;
            }
            self.history.begin_transaction(&self.recipe);
            let stroke = BrushStroke {
                points: vec![src],
                radius: size_to_radius(self.tool(ToolField::BrushSize)),
                feather: self.tool(ToolField::BrushFeather),
                flow: self.tool(ToolField::BrushFlow),
                erase: self.brush_erase != self.alt_held,
            };
            if let Some(MaskShape::Brush { strokes }) = self.active_shape_mut() {
                strokes.push(stroke);
            }
            self.drag = Some(ActiveDrag::Brush);
            self.invalidate(true);
            return true;
        }
        let handle = match self.mask_handle_at(p) {
            Some(h) => h,
            None if self.place_pending => MaskHandle::Place,
            None => return false,
        };
        self.place_pending = false;
        self.history.begin_transaction(&self.recipe);
        self.drag = Some(ActiveDrag::Mask {
            handle,
            start: src,
            shape,
        });
        true
    }

    // --- Healing ---

    pub fn heal_at(&self, p: [f32; 2]) -> Option<(usize, bool)> {
        let map = self.view_map()?;
        let selected = self.selected_heal;
        let order = selected.into_iter().chain(
            (0..self.recipe.heals.len())
                .rev()
                .filter(|i| Some(*i) != selected),
        );
        for i in order {
            let h = &self.recipe.heals[i];
            let c = *h.points.first()?;
            if Some(i) == selected && dist(p, self.screen_of(&map, add(c, h.offset))) < GRAB {
                return Some((i, true));
            }
            if dist(p, self.screen_of(&map, c)) < GRAB {
                return Some((i, false));
            }
        }
        None
    }

    fn heal_down(&mut self, p: [f32; 2]) -> bool {
        let Some(src) = self.source_at(p) else {
            return false;
        };
        if let Some((i, source)) = self.heal_at(p) {
            self.selected_heal = Some(i);
            let h = &self.recipe.heals[i];
            self.drag = Some(if source {
                ActiveDrag::HealSource {
                    start: src,
                    offset: h.offset,
                }
            } else {
                ActiveDrag::HealTarget {
                    start: src,
                    points: h.points.clone(),
                    offset: h.offset,
                }
            });
            self.history.begin_transaction(&self.recipe);
            return true;
        }
        if !self.on_image(p) {
            return false;
        }
        self.selected_heal = None;
        self.drag = Some(ActiveDrag::HealPaint { points: vec![src] });
        true
    }

    fn finish_heal_paint(&mut self, points: Vec<[f32; 2]>) {
        if self.recipe.heals.len() >= u8::MAX as usize {
            self.set_toast("This photo already has 255 heal spots");
            return;
        }
        let radius = size_to_radius(self.tool(ToolField::HealSize));
        let Some(image) = &self.pristine else {
            return;
        };
        let n = points.len() as f32;
        let sum = points.iter().fold([0.0; 2], |a, p| add(a, *p));
        let center = [sum[0] / n, sum[1] / n];
        let reach = points.iter().map(|p| dist(*p, center)).fold(0.0, f32::max);
        let spot = HealSpot {
            clone_mode: self.heal_clone,
            offset: suggest_offset(&image.proxy, center, reach + radius),
            points,
            radius,
            feather: self.tool(ToolField::HealFeather),
            opacity: self.tool(ToolField::HealOpacity),
        };
        if self.edit(|r| r.heals.push(spot)) {
            self.selected_heal = Some(self.recipe.heals.len() - 1);
        }
    }

    // --- Samplers ---

    fn pick_down(&mut self, picker: Picker, p: [f32; 2]) {
        if !self.on_image(p) {
            return;
        }
        let (Some(src), Some(image)) = (self.source_at(p), &self.working) else {
            return;
        };
        let rgb = sample_linear(image, src);
        match picker {
            Picker::WhiteBalance => {
                if rgb.iter().all(|v| *v > 0.97) || rgb.iter().all(|v| *v < 0.002) {
                    self.set_toast("Pick a neutral gray that is not clipped");
                    return;
                }
                let (temp, tint) = solve_white_balance(rgb);
                self.edit(|r| (r.color.temp, r.color.tint) = (temp.round(), tint.round()));
                self.picker = None;
                self.set_toast("White balance set from sample");
            }
            Picker::PointColor => {
                if self.recipe.point_colors.len() >= PointColor::MAX {
                    self.set_toast(format!("Up to {} point colors per photo", PointColor::MAX));
                    self.picker = None;
                    return;
                }
                let lab = linear_srgb_to_oklab(self.graded_before_mixer(rgb));
                self.edit(|r| r.point_colors.push(PointColor::new(lab)));
                self.selected_point = self.recipe.point_colors.len() - 1;
                self.picker = None;
            }
            Picker::MaskColor => {
                let picked = linear_srgb_to_oklab(rgb);
                let (m, c) = (self.selected_mask, self.selected_component);
                self.edit(|r| {
                    if let Some(MaskShape::ColorRange { lab, .. }) = component_shape(r, m, c) {
                        *lab = picked;
                    }
                });
                self.picker = None;
                self.show_overlay = true;
                self.invalidate(false);
            }
            Picker::MaskLuma => {
                let l = linear_srgb_to_oklab(rgb)[0].clamp(0.0, 1.0) * 100.0;
                let (m, c) = (self.selected_mask, self.selected_component);
                self.edit(|r| {
                    if let Some(MaskShape::LumaRange { lo, hi, .. }) = component_shape(r, m, c) {
                        *lo = (l - 12.0).max(0.0).round();
                        *hi = (l + 12.0).min(100.0).round();
                    }
                });
                self.picker = None;
            }
        }
    }

    /// The sampled color as the color mixer receives it.
    fn graded_before_mixer(&self, rgb: [f32; 3]) -> [f32; 3] {
        let r = EditRecipe {
            light: self.recipe.light,
            curves: self.recipe.curves.clone(),
            color: self.recipe.color,
            ..Default::default()
        };
        eval_global_tone_color_linear(rgb, &r)
    }

    fn tat_down(&mut self, mode: TatMode, p: [f32; 2]) {
        if !self.on_image(p) {
            return;
        }
        let (Some(src), Some(image)) = (self.source_at(p), &self.working) else {
            return;
        };
        let rgb = self.graded_before_mixer(sample_linear(image, src));
        let [_, chroma, hue] = oklab_to_oklch(linear_srgb_to_oklab(rgb));
        if chroma < 0.012 {
            self.set_toast("That area has no color to adjust");
            return;
        }
        let hue = hue.rem_euclid(360.0);
        let mut weights = HslChannel::ALL.map(|c| hue_band_weight(hue, c.oklch_hue_deg(), 46.0));
        let top = weights.iter().copied().fold(0.0, f32::max).max(1e-3);
        weights.iter_mut().for_each(|w| *w /= top);
        if let Some(i) = weights.iter().position(|w| *w == 1.0) {
            self.selected_hsl = HslChannel::ALL[i];
        }
        self.tat = Some(mode);
        self.history.begin_transaction(&self.recipe);
        self.drag = Some(ActiveDrag::Tat {
            start_y: p[1],
            weights,
            bands: self.recipe.hsl.bands,
        });
    }

    pub fn auto_ca(&mut self) {
        let Some(image) = &self.working else {
            return;
        };
        let (red, blue) = estimate_ca(&image.source);
        self.edit(|r| (r.optics.ca_red, r.optics.ca_blue) = (red.round(), blue.round()));
        self.set_toast(if red.round() == 0.0 && blue.round() == 0.0 {
            "No color fringing found"
        } else {
            "Corrected chromatic aberration"
        });
    }

    // --- Canvas dispatch ---

    pub fn canvas_down(&mut self, p: [f32; 2], double: bool) -> HostAction {
        if self.working.is_none() {
            return if self.has_photo() {
                HostAction::None
            } else {
                HostAction::Dialog(crate::state::Dialog::OpenImage)
            };
        }
        if self.space_held {
            self.drag = Some(ActiveDrag::Pan { last: p });
            return HostAction::Redraw;
        }
        if let Some(picker) = self.picker {
            self.pick_down(picker, p);
            return HostAction::Redraw;
        }
        if let Some(mode) = self.tat {
            self.tat_down(mode, p);
            return HostAction::Redraw;
        }
        let used = match self.active_tool {
            ToolCategory::Crop => {
                self.crop_down(p);
                true
            }
            ToolCategory::Masking => self.mask_down(p),
            ToolCategory::Heal => self.heal_down(p),
            _ => false,
        };
        if used {
            return HostAction::Redraw;
        }
        if double {
            self.toggle_zoom();
        } else if !self.viewport.fit {
            self.drag = Some(ActiveDrag::Pan { last: p });
        }
        HostAction::Redraw
    }

    /// Continues a canvas drag; returns `false` for drags handled elsewhere.
    pub fn canvas_drag(&mut self, drag: &mut ActiveDrag, p: [f32; 2]) -> bool {
        let Some(map) = self.view_map() else {
            return true;
        };
        let uv = self.uv_at(p);
        let src = map.to_source(uv);
        match drag {
            ActiveDrag::Crop {
                handle,
                start,
                rect,
            } => {
                let ratio = self.aspect_locked.then_some(rect.w / rect.h);
                self.recipe.geometry.crop = rect.dragged(*handle, sub(uv, *start), ratio);
                self.mark_free_crop(*handle);
                return true;
            }
            ActiveDrag::Rotate {
                start_angle,
                start_deg,
            } => {
                let r = self.crop_screen();
                let a = (p[1] - r.cy()).atan2(p[0] - r.cx());
                let turn = (a - *start_angle).to_degrees();
                let turn = (turn + 180.0).rem_euclid(360.0) - 180.0;
                let k = if self.shift_held { 0.2 } else { 1.0 };
                let deg = ((*start_deg + turn * k) * 10.0).round() / 10.0;
                self.recipe.geometry.straighten_deg = deg.clamp(-45.0, 45.0);
            }
            ActiveDrag::Mask {
                handle,
                start,
                shape,
            } => {
                let next = drag_shape(shape, *handle, *start, src, self.shift_held);
                if let Some(s) = self.active_shape_mut() {
                    *s = next;
                }
            }
            ActiveDrag::Brush => {
                if let Some(MaskShape::Brush { strokes }) = self.active_shape_mut()
                    && let Some(s) = strokes.last_mut()
                    && s.points
                        .last()
                        .is_none_or(|l| dist(*l, src) > s.radius * 0.12)
                {
                    s.points.push(src);
                } else {
                    return true;
                }
            }
            ActiveDrag::HealPaint { points } => {
                let r = size_to_radius(self.tool(ToolField::HealSize));
                if points.last().is_none_or(|l| dist(*l, src) > r * 0.35) {
                    points.push(src);
                }
                return true;
            }
            ActiveDrag::HealTarget {
                start,
                points,
                offset,
            } => {
                let d = sub(src, *start);
                if let Some(h) = self
                    .selected_heal
                    .and_then(|i| self.recipe.heals.get_mut(i))
                {
                    h.points = points.iter().map(|q| add(*q, d)).collect();
                    h.offset = sub(*offset, d);
                }
            }
            ActiveDrag::HealSource { start, offset } => {
                if let Some(h) = self
                    .selected_heal
                    .and_then(|i| self.recipe.heals.get_mut(i))
                {
                    h.offset = add(*offset, sub(src, *start));
                }
            }
            ActiveDrag::Tat {
                start_y,
                weights,
                bands,
            } => {
                let delta = (*start_y - p[1]) * if self.shift_held { 0.1 } else { 0.5 };
                let mode = self.tat.unwrap_or(TatMode::Sat);
                for (i, b) in self.recipe.hsl.bands.iter_mut().enumerate() {
                    *b = bands[i];
                    let v = match mode {
                        TatMode::Hue => &mut b.hue,
                        TatMode::Sat => &mut b.saturation,
                        TatMode::Lum => &mut b.luminance,
                    };
                    *v = (*v + delta * weights[i]).round().clamp(-100.0, 100.0);
                }
            }
            _ => return false,
        }
        self.invalidate(true);
        true
    }

    fn mark_free_crop(&mut self, handle: CropHandle) {
        if handle != CropHandle::MOVE && !self.aspect_locked {
            self.recipe.geometry.aspect_preset = enki_core::recipe::AspectPreset::Free;
        }
    }

    pub fn canvas_up(&mut self, drag: &ActiveDrag) {
        if let ActiveDrag::HealPaint { points } = drag {
            self.finish_heal_paint(points.clone());
        }
    }

    pub fn toggle_zoom(&mut self) {
        let Some((w, h)) = self.view_size() else {
            return;
        };
        let c = self.canvas_area;
        let cursor = if c.contains(self.pointer[0], self.pointer[1]) {
            [self.pointer[0] - c.x, self.pointer[1] - c.y]
        } else {
            [c.w * 0.5, c.h * 0.5]
        };
        self.viewport.toggle_100(cursor, [c.w, c.h], [w, h]);
    }

    pub fn zoom_by(&mut self, factor: f32, at: Option<[f32; 2]>) {
        let Some((w, h)) = self.view_size() else {
            return;
        };
        let c = self.canvas_area;
        let [x, y] = at.map_or([c.w * 0.5, c.h * 0.5], |p| [p[0] - c.x, p[1] - c.y]);
        self.viewport.zoom_at(factor, x, y, c.w, c.h, w, h);
    }

    /// `[` / `]`: resize the active brush, or change its feather with `Shift`.
    pub fn step_brush(&mut self, up: bool, feather: bool) -> bool {
        let (tool, spot) = match (self.active_tool, feather) {
            (ToolCategory::Heal, false) => (ToolField::HealSize, HealField::Size),
            (ToolCategory::Heal, true) => (ToolField::HealFeather, HealField::Feather),
            (ToolCategory::Masking, false) => (ToolField::BrushSize, HealField::Size),
            (ToolCategory::Masking, true) => (ToolField::BrushFeather, HealField::Feather),
            _ => return false,
        };
        let step = if feather { 5.0 } else { 3.0 };
        let step = if up { step } else { -step };
        self.nudge_slider(SliderId::Tool(tool), step);
        if let (ToolCategory::Heal, Some(i)) = (self.active_tool, self.selected_heal) {
            self.nudge_slider(SliderId::Heal(i as u8, spot), step);
        }
        true
    }

    /// `Delete`: remove the selected on-canvas object of the active tool.
    pub fn delete_selected(&mut self) -> bool {
        match self.active_tool {
            ToolCategory::Heal => {
                let Some(i) = self.selected_heal else {
                    return false;
                };
                self.edit(|r| {
                    r.heals.remove(i);
                });
                self.selected_heal = None;
                true
            }
            ToolCategory::Masking => {
                let Some(i) = self.selected_mask else {
                    return false;
                };
                self.edit(|r| {
                    r.masks.remove(i);
                });
                self.selected_mask = self.recipe.masks.len().checked_sub(1);
                self.selected_component = 0;
                true
            }
            _ => false,
        }
    }

    // --- Cursor ---

    pub fn canvas_cursor(&self) -> CursorKind {
        let p = self.pointer;
        if self.working.is_none() {
            return CursorKind::Pointer;
        }
        if self.space_held {
            return CursorKind::Grab;
        }
        if self.picker.is_some() || self.tat.is_some() {
            return CursorKind::Crosshair;
        }
        match self.active_tool {
            ToolCategory::Crop => match self.crop_handle_at(p) {
                Some(CropHandle { x: 0, y: 0 }) => CursorKind::Grab,
                Some(CropHandle { x: 0, .. }) => CursorKind::ResizeV,
                Some(CropHandle { y: 0, .. }) => CursorKind::ResizeH,
                Some(h) if h.x == h.y => CursorKind::ResizeNwSe,
                Some(_) => CursorKind::ResizeNeSw,
                None => CursorKind::Crosshair,
            },
            ToolCategory::Masking => match self.active_shape() {
                Some(MaskShape::Brush { .. }) if self.on_image(p) => CursorKind::Hidden,
                _ if self.mask_handle_at(p).is_some() => CursorKind::Grab,
                _ if self.place_pending => CursorKind::Crosshair,
                _ => CursorKind::Default,
            },
            ToolCategory::Heal if self.heal_at(p).is_some() => CursorKind::Grab,
            ToolCategory::Heal if self.on_image(p) => CursorKind::Hidden,
            _ if !self.viewport.fit => CursorKind::Grab,
            _ => CursorKind::Default,
        }
    }
}

fn component_shape(r: &mut EditRecipe, mask: Option<usize>, comp: usize) -> Option<&mut MaskShape> {
    let m = r.masks.get_mut(mask?)?;
    Some(&mut m.components.get_mut(comp)?.shape)
}

/// New shape after dragging `handle` from `start` to `now` in source space.
fn drag_shape(
    shape: &MaskShape,
    handle: MaskHandle,
    start: [f32; 2],
    now: [f32; 2],
    constrain: bool,
) -> MaskShape {
    let d = sub(now, start);
    let snap = |from: [f32; 2], to: [f32; 2]| {
        if !constrain {
            return to;
        }
        let v = sub(to, from);
        let len = v[0].hypot(v[1]);
        let step = std::f32::consts::FRAC_PI_4;
        let a = (v[1].atan2(v[0]) / step).round() * step;
        [from[0] + a.cos() * len, from[1] + a.sin() * len]
    };
    match shape {
        MaskShape::Linear { from, to } => {
            let (from, to) = match handle {
                MaskHandle::From => (snap(*to, add(*from, d)), *to),
                MaskHandle::To => (*from, snap(*from, add(*to, d))),
                MaskHandle::Place => (start, snap(start, now)),
                _ => (add(*from, d), add(*to, d)),
            };
            MaskShape::Linear { from, to }
        }
        MaskShape::Radial {
            center,
            radius,
            angle_deg,
            feather,
        } => {
            let mut out = (*center, *radius, *angle_deg);
            let local = rotate(sub(now, *center), -angle_deg);
            match handle {
                MaskHandle::RadiusX => {
                    out.1[0] = local[0].abs();
                    if constrain {
                        out.1[1] = radius[1] / radius[0] * out.1[0];
                    }
                }
                MaskHandle::RadiusY => {
                    out.1[1] = local[1].abs();
                    if constrain {
                        out.1[0] = radius[0] / radius[1] * out.1[1];
                    }
                }
                MaskHandle::Rotate => {
                    let v = sub(now, *center);
                    let deg = v[1].atan2(v[0]).to_degrees();
                    out.2 = if constrain {
                        (deg / 15.0).round() * 15.0
                    } else {
                        deg
                    };
                }
                MaskHandle::Place => {
                    let r = [d[0].abs(), d[1].abs()];
                    let r = if constrain { [r[0].max(r[1]); 2] } else { r };
                    out = (start, r, 0.0);
                }
                _ => out.0 = add(*center, d),
            }
            MaskShape::Radial {
                center: out.0,
                radius: out.1.map(|r| r.max(0.005)),
                angle_deg: out.2,
                feather: *feather,
            }
        }
        other => other.clone(),
    }
}

/// Default crop for an aspect preset inside a frame of `frame_aspect`.
pub fn aspect_crop(target: f32, frame_aspect: f32) -> CropRect {
    let k = target / frame_aspect;
    let (w, h) = if k > 1.0 { (1.0, 1.0 / k) } else { (k, 1.0) };
    CropRect {
        x: (1.0 - w) * 0.5,
        y: (1.0 - h) * 0.5,
        w,
        h,
    }
}

/// Text sign shown before a component row.
pub const fn op_symbol(op: MaskOp) -> &'static str {
    match op {
        MaskOp::Add => "+",
        MaskOp::Subtract => "-",
        MaskOp::Intersect => "x",
    }
}
