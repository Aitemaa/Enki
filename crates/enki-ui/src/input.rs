//! Pointer, wheel, keyboard, and text handling shared by every platform shell.

use std::time::{Duration, Instant};

use enki_core::curve::{ToneCurveParams, insert_point, move_point, remove_point};
use enki_core::local::MaskOp;
use enki_core::recipe::{EditRecipe, GeometryParams, GradingWheelKind};
use enki_core::slider::SliderId;

use crate::ToolCategory;
use crate::paint::Area;
use crate::panels::CURVE_PAD;
use crate::state::{
    ActiveDrag, ColorSubTab, CursorKind, CurveMode, DarkroomState, Dialog, ExportScope,
    GradingViewMode, HitRegion, HitTarget, HostAction, LightSubTab, NUDGE_TIME, Picker, TextEdit,
    TextTarget,
};
use crate::tools::MaskHandle;

/// Normalized key emitted by the native backends; characters are lowercase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Escape,
    Enter,
    Tab,
    Space,
    Left,
    Right,
    Up,
    Down,
    Backspace,
    Delete,
}

/// Keyboard modifier flags.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const HOLD: Duration = Duration::from_millis(300);
/// Distance outside the curve graph at which a dragged point is removed.
const THROW_AWAY: f32 = 40.0;
const SCROLL_LOCK: Duration = Duration::from_millis(500);
const REDRAW: HostAction = HostAction::Redraw;

impl DarkroomState {
    pub fn hit_test(&self, x: f32, y: f32) -> Option<HitRegion> {
        let mut regions = self.hit_regions.iter().rev();
        regions.find(|r| r.area.contains(x, y)).copied()
    }

    /// Regions come from the last painted frame, which queued input can already have outdated.
    fn target_exists(&self, target: HitTarget) -> bool {
        use HitTarget as T;
        let mask = || self.selected_mask.and_then(|i| self.recipe.masks.get(i));
        match target {
            T::MaskSelect(i)
            | T::MaskVisible(i)
            | T::MaskInvert(i)
            | T::MaskDuplicate(i)
            | T::MaskDelete(i)
            | T::EditText(TextTarget::MaskName(i)) => i < self.recipe.masks.len(),
            T::ComponentSelect(i)
            | T::ComponentOp(i)
            | T::ComponentInvert(i)
            | T::ComponentDelete(i) => mask().is_some_and(|m| i < m.components.len()),
            T::PointSwatch(i) | T::PointDelete(i) => i < self.recipe.point_colors.len(),
            T::EditText(TextTarget::PresetName(i)) => i < self.user_presets.len(),
            T::EditText(TextTarget::VersionName(i)) => i < self.versions.len(),
            T::FilmstripItem(i) => i < self.filmstrip.len(),
            _ => true,
        }
    }

    // --- Pointer ---

    pub fn on_pointer_move(&mut self, x: f32, y: f32) -> HostAction {
        self.pointer = [x, y];
        if let Some(mut drag) = self.drag.take() {
            if !self.canvas_drag(&mut drag, [x, y]) {
                self.panel_drag(&mut drag, [x, y]);
            }
            self.drag = Some(drag);
            return REDRAW;
        }
        let hovered = self.hit_test(x, y).map(|r| r.target);
        let changed = hovered != self.hovered;
        self.hovered = hovered;
        if changed {
            self.peek_hovered();
        }
        let live_cursor = matches!(self.active_tool, ToolCategory::Masking | ToolCategory::Heal)
            && hovered == Some(HitTarget::Canvas);
        if changed || live_cursor {
            REDRAW
        } else {
            HostAction::None
        }
    }

    pub fn on_pointer_leave(&mut self) -> HostAction {
        if self.drag.is_some() {
            return HostAction::None;
        }
        self.pointer = [-1.0; 2];
        self.hovered = None;
        self.set_peek(None);
        REDRAW
    }

    /// Shows presets and versions on the canvas while hovering their cards.
    fn peek_hovered(&mut self) {
        let look = |p: Option<&enki_core::preset::Preset>, base: &EditRecipe| {
            p.map(|p| {
                let mut r = base.clone();
                r.apply_from(&p.recipe, p.mask);
                r.clamp_in_place();
                r
            })
        };
        let recipe = match self.hovered {
            Some(HitTarget::ApplyBuiltinPreset(i)) => look(self.preset_at(false, i), &self.recipe),
            Some(HitTarget::ApplyUserPreset(i)) => look(self.preset_at(true, i), &self.recipe),
            Some(HitTarget::RestoreVersion(i)) => self.versions.get(i).map(|v| v.recipe.clone()),
            Some(HitTarget::RestoreOriginalVersion) => Some(EditRecipe::default()),
            _ => None,
        };
        self.set_peek(recipe.filter(|_| self.working.is_some()));
    }

    fn panel_drag(&mut self, drag: &mut ActiveDrag, [x, y]: [f32; 2]) {
        match drag {
            ActiveDrag::Slider {
                id,
                track,
                start_x,
                start_val,
            } => {
                let s = id.spec();
                let fine = if self.shift_held { 0.1 } else { 1.0 };
                *start_val += (x - *start_x) / track.w.max(1.0) * (s.max - s.min) * fine;
                *start_x = x;
                let step = if self.shift_held && s.decimals > 1 {
                    0.01
                } else {
                    s.step
                };
                self.set_slider_value(*id, (*start_val / step).round() * step);
                if !matches!(id, SliderId::Tool(_)) {
                    self.invalidate(true);
                }
            }
            ActiveDrag::CurvePoint { index, graph } => {
                let (cx, cy) = curve_xy(*graph, x, y);
                let i = *index;
                if let Some(pts) = self.curve_points_mut() {
                    move_point(pts, i, cx, cy);
                }
                self.invalidate(true);
            }
            ActiveDrag::CurveSplit { index, graph } => {
                let (cx, _) = curve_xy(*graph, x, y);
                let p = &mut self.recipe.curves.parametric;
                p.splits[*index] = cx;
                p.clamp_in_place();
                self.invalidate(true);
            }
            ActiveDrag::GradingWheel {
                kind,
                disc,
                locked_hue,
                locked_sat,
            } => {
                let (hue, sat) = wheel_polar(*disc, x, y);
                let w = self.recipe.grading.wheel_mut(*kind);
                w.hue = if self.shift_held { *locked_hue } else { hue };
                w.sat = if self.ctrl_held && !self.shift_held {
                    *locked_sat
                } else {
                    sat
                };
                self.invalidate(true);
            }
            ActiveDrag::ExportQuality { track } => {
                let t = ((x - track.x) / track.w.max(1.0)).clamp(0.0, 1.0);
                self.export_options.quality = (50.0 + t * 50.0).round() as u8;
            }
            ActiveDrag::SplitWipe => {
                let a = self.image_area;
                self.split_wipe = Some(((x - a.x) / a.w.max(1.0)).clamp(0.02, 0.98));
            }
            ActiveDrag::Pan { last } => {
                self.viewport.pan_x += x - last[0];
                self.viewport.pan_y += y - last[1];
                *last = [x, y];
            }
            ActiveDrag::Scroll { start_y, start } => {
                let view = (self.canvas_area.h - crate::panels::HEADER_H).max(1.0);
                let ratio = (view + self.inspector_overflow) / view;
                self.scroll_inspector(*start + (y - *start_y) * ratio - self.inspector_scroll);
            }
            _ => {}
        }
    }

    fn scroll_inspector(&mut self, by: f32) {
        self.inspector_scroll =
            (self.inspector_scroll + by).clamp(0.0, self.inspector_overflow.max(0.0));
    }

    pub fn on_pointer_down(&mut self, button: MouseButton) -> HostAction {
        let [x, y] = self.pointer;
        let Some(HitRegion { area, target }) = self.hit_test(x, y) else {
            return HostAction::None;
        };
        if !self.target_exists(target) {
            return HostAction::None;
        }
        self.finish_drag();
        if let Some(e) = &self.text_edit
            && target != HitTarget::EditText(e.target)
        {
            self.commit_text();
        }
        match button {
            MouseButton::Left => {}
            MouseButton::Middle => {
                if target == HitTarget::Canvas && self.working.is_some() {
                    self.drag = Some(ActiveDrag::Pan { last: [x, y] });
                }
                return REDRAW;
            }
            MouseButton::Right => return self.right_click(area, target),
        }
        let now = Instant::now();
        let double = self
            .last_click
            .is_some_and(|(t, hit)| hit == target && now.duration_since(t) < DOUBLE_CLICK);
        self.last_click = (!double).then_some((now, target));
        if target == HitTarget::Canvas {
            return self.canvas_down([x, y], double);
        }
        self.press(area, target, double)
    }

    pub fn on_pointer_up(&mut self) -> HostAction {
        let Some(drag) = self.drag.take() else {
            return HostAction::None;
        };
        self.canvas_up(&drag);
        self.drop_curve_point(&drag);
        self.finish_drag();
        self.invalidate(false);
        self.hovered = self
            .hit_test(self.pointer[0], self.pointer[1])
            .map(|r| r.target);
        REDRAW
    }

    fn right_click(&mut self, area: Area, target: HitTarget) -> HostAction {
        match target {
            HitTarget::Slider(id) | HitTarget::SliderLabel(id) | HitTarget::SliderValue(id) => {
                self.reset_slider(id);
            }
            HitTarget::CurveCanvas => {
                if let Some(i) = self.curve_point_near(area.inset(CURVE_PAD)) {
                    self.remove_curve_point(i);
                }
            }
            HitTarget::GradingWheel(k) => {
                self.edit(|r| *r.grading.wheel_mut(k) = Default::default());
            }
            _ => return HostAction::None,
        }
        REDRAW
    }

    fn begin(&mut self) -> bool {
        if self.working.is_none() {
            return false;
        }
        self.history.begin_transaction(&self.recipe);
        true
    }

    fn curve_point_near(&self, graph: Area) -> Option<usize> {
        let [x, y] = self.pointer;
        let d = |p: &enki_core::curve::CurvePoint| {
            (graph.x + p.x * graph.w - x).hypot(graph.bottom() - p.y * graph.h - y)
        };
        let pts = self.curve_points().iter().enumerate();
        pts.map(|(i, p)| (i, d(p)))
            .filter(|(_, d)| *d < 11.0)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    /// A curve point let go well outside the graph is thrown away.
    fn drop_curve_point(&mut self, drag: &ActiveDrag) {
        let &ActiveDrag::CurvePoint { index, graph } = drag else {
            return;
        };
        let [x, y] = self.pointer;
        if !graph.inset(-THROW_AWAY).contains(x, y) {
            if let Some(pts) = self.curve_points_mut() {
                remove_point(pts, index);
            }
            self.selected_curve_pt = None;
        }
    }

    fn remove_curve_point(&mut self, index: usize) {
        if self.begin() {
            if let Some(pts) = self.curve_points_mut() {
                remove_point(pts, index);
            }
            self.selected_curve_pt = None;
            self.finish_drag();
        }
    }

    pub fn reset_slider(&mut self, id: SliderId) {
        self.set_slider(id, id.spec().default);
    }

    /// Sets a slider to an exact value as one undo step.
    pub fn set_slider(&mut self, id: SliderId, value: f32) {
        if matches!(id, SliderId::Tool(_)) {
            self.set_slider_value(id, value);
        } else {
            self.edit(|r| id.set(r, value));
        }
    }

    /// Wheel or key nudge; quick repeats merge into one undo step.
    pub fn nudge_slider(&mut self, id: SliderId, steps: f32) {
        let s = id.spec();
        let next = self.slider_value(id) + steps * s.step;
        if matches!(id, SliderId::Tool(_)) {
            self.set_slider_value(id, next);
            return;
        }
        if self.nudge_due.is_none() && !self.begin() {
            return;
        }
        self.set_slider_value(id, next);
        self.nudge_due = Some(Instant::now() + NUDGE_TIME);
        self.invalidate(true);
    }

    fn press(&mut self, area: Area, target: HitTarget, double: bool) -> HostAction {
        use HitTarget as T;
        let [x, y] = self.pointer;
        match target {
            T::Canvas | T::Inspector | T::FilmstripArea | T::ModalBody => {}
            T::TopOpen if self.shift_held => return HostAction::Dialog(Dialog::OpenFolder),
            T::TopOpen => return HostAction::Dialog(Dialog::OpenImage),
            T::TopZoomToggle => self.toggle_zoom(),
            T::TopBeforeAfter => self.toggle_before(),
            T::TopSplitWipe => self.toggle_split(),
            T::TopClipping | T::HistogramToggleClip => self.toggle_clipping(),
            T::TopMat => self.cycle_mat(),
            T::TopUndo => {
                self.undo();
            }
            T::TopRedo => {
                self.redo();
            }
            T::TopExport => self.show_export(),
            T::TopHelp => self.show_shortcuts = !self.show_shortcuts,
            T::ToolRail(t) => self.enter_tool(t),
            T::InspectorScroll => {
                self.drag = Some(ActiveDrag::Scroll {
                    start_y: y,
                    start: self.inspector_scroll,
                });
            }
            T::ResetActivePanel => {
                let reset = self.panel_reset();
                self.edit(|r| *r = reset);
                self.set_toast("Panel reset");
            }

            T::SliderLabel(id) | T::Slider(id) if double => self.reset_slider(id),
            T::SliderLabel(_) => {}
            T::Slider(id) => self.grab_slider(id, area),
            T::SliderValue(id) => {
                if self.working.is_some() || matches!(id, SliderId::Tool(_)) {
                    let v = self.format_slider(id);
                    let text = v.trim_start_matches('+').trim_end_matches(" K").to_string();
                    self.start_text(TextTarget::Slider(id), text);
                }
            }
            T::EditText(t) => return self.click_text(t, double),

            T::LightSubTab(t) => self.light_subtab = t,
            T::CurveMode(m) => {
                self.curve_mode = m;
                self.selected_curve_pt = None;
            }
            T::CurveCanvas => self.press_curve(area.inset(CURVE_PAD), double),
            T::CurveSplit(index) => {
                if double {
                    self.edit(|r| {
                        r.curves.parametric.splits[index] = [0.25, 0.5, 0.75][index];
                    });
                } else if self.begin() {
                    self.drag = Some(ActiveDrag::CurveSplit {
                        index,
                        graph: Area::new(
                            self.canvas_area.right() + 14.0 + CURVE_PAD,
                            0.0,
                            crate::INSPECTOR_WIDTH as f32 - 28.0 - CURVE_PAD * 2.0,
                            1.0,
                        ),
                    });
                }
            }
            T::CurvePreset(p) => {
                if self.begin() {
                    if let Some(pts) = self.curve_points_mut() {
                        *pts = p.points();
                    }
                    self.selected_curve_pt = None;
                    self.finish_drag();
                }
            }

            T::ColorSubTab(t) => {
                self.color_subtab = t;
                self.tat = None;
                self.inspector_scroll = self.inspector_scroll.min(240.0);
            }
            T::WbPreset(p) => self.apply_wb_preset(p),
            T::Pick(p) => self.toggle_picker(p),
            T::Tat(m) => {
                self.picker = None;
                self.tat = (self.tat != Some(m) && self.working.is_some()).then_some(m);
            }
            T::GradingView(v) => {
                self.grading_view = v;
                if let GradingViewMode::Single(k) = v {
                    self.active_grading_wheel = k;
                }
            }
            T::GradingWheel(k) if double => {
                self.edit(|r| *r.grading.wheel_mut(k) = Default::default());
            }
            T::GradingWheel(kind) => self.grab_wheel(kind, area),
            T::HslChannel(c) => self.selected_hsl = c,
            T::HslBwToggle => {
                self.edit(|r| r.hsl.bw_mix ^= true);
            }
            T::PointSwatch(i) => self.selected_point = i,
            T::PointDelete(i) => {
                self.edit(|r| {
                    r.point_colors.remove(i);
                });
            }

            T::LutNone => self.clear_lut(),
            T::LutBuiltin(k) => self.apply_builtin_lut(k),
            T::LutLoadCube if self.working.is_some() => return HostAction::Dialog(Dialog::LoadLut),
            T::LutBakeCube if self.working.is_some() => return HostAction::Dialog(Dialog::SaveLut),
            T::ImportXmp if self.working.is_some() => return HostAction::Dialog(Dialog::ImportXmp),
            T::ExportXmp if self.working.is_some() => return HostAction::Dialog(Dialog::SaveXmp),
            T::LutLoadCube | T::LutBakeCube | T::ImportXmp | T::ExportXmp => {
                self.set_toast("Open a photo first");
            }
            T::LutPlacement(p) => {
                self.edit(|r| r.lut.placement = p);
            }

            T::AspectPreset(p) => self.apply_aspect_preset(p),
            T::AspectLock => self.aspect_locked = !self.aspect_locked,
            T::CropGuide(g) => self.crop_guide = g,
            T::RotateCcw => {
                self.edit(|r| r.geometry.rotate_ccw());
            }
            T::RotateCw => {
                self.edit(|r| r.geometry.rotate_cw());
            }
            T::FlipH => {
                self.edit(|r| r.geometry.mirror_h());
            }
            T::FlipV => {
                self.edit(|r| r.geometry.mirror_v());
            }
            T::ResetCrop => {
                self.edit(|r| {
                    r.geometry = GeometryParams {
                        perspective: r.geometry.perspective,
                        ..Default::default()
                    };
                });
                self.aspect_locked = false;
            }
            T::ResetPerspective => {
                self.edit(|r| r.geometry.perspective = Default::default());
            }
            T::AutoTone => self.apply_auto_tone(),
            T::AutoWb => self.apply_wb_preset(enki_core::local::WbPreset::Auto),
            T::AutoCa => self.auto_ca(),

            T::MaskAdd(k) => self.add_mask(k),
            T::MaskComponentAdd(k) => self.add_component(k),
            T::MaskSelect(i) => {
                if double {
                    let name = self.recipe.masks[i].name.clone();
                    self.start_text(TextTarget::MaskName(i), name);
                }
                if self.selected_mask != Some(i) {
                    self.selected_mask = Some(i);
                    self.selected_component = 0;
                    self.place_pending = false;
                    self.selected_curve_pt = None;
                    self.invalidate(false);
                }
            }
            T::MaskVisible(i) => {
                self.edit(|r| r.masks[i].enabled ^= true);
            }
            T::MaskInvert(i) => {
                self.edit(|r| r.masks[i].invert ^= true);
            }
            T::MaskDuplicate(i) => {
                if self.recipe.masks.len() < u8::MAX as usize {
                    self.edit(|r| {
                        let mut m = r.masks[i].clone();
                        m.name.push_str(" copy");
                        r.masks.insert(i + 1, m);
                    });
                    self.selected_mask = Some(i + 1);
                    self.invalidate(false);
                }
            }
            T::MaskDelete(i) => {
                self.edit(|r| {
                    r.masks.remove(i);
                });
                self.place_pending = false;
                self.selected_mask = self.recipe.masks.len().checked_sub(1).map(|n| n.min(i));
                self.selected_component = 0;
                self.invalidate(false);
            }
            T::MaskOpFor(o) => self.mask_op = o,
            T::ComponentSelect(i) => {
                self.selected_component = i;
                self.place_pending = false;
            }
            T::ComponentOp(c) => {
                if let Some(m) = self.selected_mask {
                    self.edit(|r| {
                        let op = &mut r.masks[m].components[c].op;
                        *op = match *op {
                            MaskOp::Add => MaskOp::Subtract,
                            MaskOp::Subtract => MaskOp::Intersect,
                            MaskOp::Intersect => MaskOp::Add,
                        };
                    });
                }
            }
            T::ComponentInvert(c) => {
                if let Some(m) = self.selected_mask {
                    self.edit(|r| r.masks[m].components[c].invert ^= true);
                }
            }
            T::ComponentDelete(c) => {
                if let Some(m) = self.selected_mask {
                    if self.recipe.masks[m].components.len() == 1 {
                        return self.press(area, T::MaskDelete(m), false);
                    }
                    self.edit(|r| {
                        r.masks[m].components.remove(c);
                    });
                }
            }
            T::MaskOverlay => self.toggle_overlay(),
            T::MaskSubTab(t) => {
                self.mask_subtab = t;
                self.selected_curve_pt = None;
            }
            T::BrushErase(on) => self.brush_erase = on,
            T::HealMode(clone) => match self.selected_heal {
                Some(i) => {
                    self.edit(|r| r.heals[i].clone_mode = clone);
                }
                None => self.heal_clone = clone,
            },
            T::HealDelete => {
                self.delete_selected();
            }
            T::HealClear => {
                self.edit(|r| r.heals.clear());
            }

            T::CopySettings => self.copy_settings(),
            T::PasteSettings => self.paste_settings(),
            T::CopyMaskToggle(f) => *f.slot(&mut self.copy_mask) ^= true,
            T::SaveUserPreset => {
                if self.working.is_some() {
                    self.save_current_as_user_preset();
                }
            }
            T::ApplyBuiltinPreset(i) => self.apply_preset_at(false, i),
            T::ApplyUserPreset(i) => self.apply_preset_at(true, i),
            T::DeleteUserPreset(i) => self.delete_user_preset_at(i),
            T::SaveVersionSnapshot => self.save_named_version(),
            T::RestoreOriginalVersion => self.restore_original_version(),
            T::RestoreVersion(i) => self.restore_version(i),
            T::DeleteVersion(i) => self.delete_version(i),
            T::SidecarToggle => self.toggle_sidecar(),

            T::FilmstripItem(i) => self.click_strip(i),
            T::SplitDivider => self.drag = Some(ActiveDrag::SplitWipe),

            T::ExportScope(s) => self.export_scope = s,
            T::ExportFormat(f) => self.export_options.format = f,
            T::ExportLongEdge(e) => self.export_options.max_long_edge = e,
            T::ExportQualitySlider => {
                let mut drag = ActiveDrag::ExportQuality { track: area };
                self.panel_drag(&mut drag, [x, y]);
                self.drag = Some(drag);
            }
            T::ExportChroma(on) => self.export_options.full_chroma = on,
            T::ExportSixteen(on) => self.export_options.sixteen_bit = on,
            T::ExportP3(on) => self.export_options.display_p3 = on,
            T::ExportKeepExif => self.export_options.keep_exif ^= true,
            T::ExportConfirm => {
                return HostAction::Dialog(match self.export_scope {
                    ExportScope::CurrentPhoto => Dialog::SaveExport,
                    _ => Dialog::BatchFolder,
                });
            }
            T::ExportCancelRun => {
                if let Some(run) = &self.export_run {
                    run.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
            T::CloseModal => {
                self.show_export_modal = false;
                self.show_shortcuts = false;
            }
            T::DismissError => self.error_message = None,
        }
        REDRAW
    }

    fn grab_slider(&mut self, id: SliderId, area: Area) {
        if !matches!(id, SliderId::Tool(_)) && !self.begin() {
            return;
        }
        let s = id.spec();
        let x = self.pointer[0];
        let current = self.slider_value(id);
        let thumb = area.x + id.value_to_norm(current) * area.w;
        let start_val = if (x - thumb).abs() < 9.0 {
            current
        } else {
            let v = s.min + (x - area.x) / area.w * (s.max - s.min);
            self.set_slider_value(id, (v / s.step).round() * s.step);
            if !matches!(id, SliderId::Tool(_)) {
                self.invalidate(true);
            }
            v
        };
        self.drag = Some(ActiveDrag::Slider {
            id,
            track: area,
            start_x: x,
            start_val,
        });
    }

    fn grab_wheel(&mut self, kind: GradingWheelKind, disc: Area) {
        if !self.begin() {
            return;
        }
        self.active_grading_wheel = kind;
        let v = self.recipe.grading.wheel(kind);
        let mut drag = ActiveDrag::GradingWheel {
            kind,
            disc,
            locked_hue: v.hue,
            locked_sat: v.sat.max(if self.ctrl_held { 12.0 } else { 0.0 }),
        };
        let p = self.pointer;
        self.panel_drag(&mut drag, p);
        self.drag = Some(drag);
    }

    fn press_curve(&mut self, graph: Area, double: bool) {
        if self.curve_mode == CurveMode::Parametric && !self.recipe_mask_curve() {
            return;
        }
        let near = self.curve_point_near(graph);
        if let (true, Some(i)) = (double, near) {
            self.remove_curve_point(i);
            return;
        }
        if !self.begin() {
            return;
        }
        let index = near.or_else(|| {
            let (x, y) = curve_xy(graph, self.pointer[0], self.pointer[1]);
            self.curve_points_mut().map(|pts| insert_point(pts, x, y))
        });
        self.selected_curve_pt = index;
        if let Some(index) = index {
            self.drag = Some(ActiveDrag::CurvePoint { index, graph });
            self.invalidate(true);
        }
    }

    fn apply_preset_at(&mut self, user: bool, index: usize) {
        if let Some(p) = self.preset_at(user, index).cloned()
            && self.working.is_some()
        {
            self.apply_preset(&p);
        }
    }

    fn click_strip(&mut self, index: usize) {
        let active = self.filmstrip_index;
        if self.ctrl_held {
            if self.selected_count() == 0
                && let Some(i) = active.and_then(|i| self.filmstrip.get_mut(i))
            {
                i.selected = true;
            }
            if active != Some(index) || self.selected_count() > 1 {
                self.filmstrip[index].selected ^= true;
            }
        } else if self.shift_held {
            let from = active.unwrap_or(index);
            let range = from.min(index)..=from.max(index);
            for (i, item) in self.filmstrip.iter_mut().enumerate() {
                item.selected = range.contains(&i);
            }
        } else {
            self.filmstrip.iter_mut().for_each(|i| i.selected = false);
            self.nav_back = active.is_some_and(|a| index < a);
            self.goto_photo(index);
            return;
        }
        self.export_scope = if self.selected_count() > 0 {
            ExportScope::Selected
        } else {
            ExportScope::CurrentPhoto
        };
    }

    // --- Panel reset ---

    /// The recipe with everything the visible panel controls back at its default.
    fn panel_reset(&self) -> EditRecipe {
        let mut r = self.recipe.clone();
        let d = EditRecipe::default();
        match self.active_tool {
            ToolCategory::Crop => r.geometry = d.geometry,
            ToolCategory::Light if self.light_subtab == LightSubTab::Basic => r.light = d.light,
            ToolCategory::Light => r.curves = ToneCurveParams::default(),
            ToolCategory::Color => {
                r.color = d.color;
                match self.color_subtab {
                    ColorSubTab::Mix => r.hsl = d.hsl,
                    ColorSubTab::Point => r.point_colors = d.point_colors,
                    ColorSubTab::Grading => r.grading = d.grading,
                }
            }
            ToolCategory::Lut => r.lut = d.lut,
            ToolCategory::Effects => r.effects = d.effects,
            ToolCategory::Detail => r.detail = d.detail,
            ToolCategory::Optics => r.optics = d.optics,
            ToolCategory::Masking => r.masks = d.masks,
            ToolCategory::Heal => r.heals = d.heals,
            ToolCategory::Auto | ToolCategory::Presets | ToolCategory::Versions => {}
        }
        r
    }

    pub fn panel_modified(&self) -> bool {
        self.panel_reset() != self.recipe
    }

    // --- View toggles ---

    fn toggle_before(&mut self) {
        self.show_before = !self.show_before;
        self.split_wipe = None;
        self.invalidate(false);
    }

    fn toggle_split(&mut self) {
        self.split_wipe = self.split_wipe.is_none().then_some(0.5);
        self.show_before = false;
        self.invalidate(false);
    }

    fn toggle_clipping(&mut self) {
        self.show_clipping = !self.show_clipping;
        self.invalidate(false);
    }

    fn toggle_overlay(&mut self) {
        self.show_overlay = !self.show_overlay;
        self.mask_alpha = false;
        self.invalidate(false);
    }

    fn cycle_mat(&mut self) {
        self.config.mat = self.config.mat.next();
        self.save_config();
    }

    fn toggle_picker(&mut self, p: Picker) {
        self.tat = None;
        self.place_pending = false;
        self.picker = (self.picker != Some(p) && self.working.is_some()).then_some(p);
    }

    fn show_export(&mut self) {
        if self.working.is_none() {
            self.set_toast("Open a photo first");
        } else {
            self.show_shortcuts = false;
            self.show_export_modal = !self.show_export_modal;
        }
    }

    // --- Wheel ---

    /// `dy` and `dx` are in wheel notches; positive is down or right.
    pub fn on_scroll(&mut self, dx: f32, dy: f32) -> HostAction {
        if self.drag.is_some() || (dx == 0.0 && dy == 0.0) {
            return HostAction::None;
        }
        let along = if dy.abs() >= dx.abs() { dy } else { dx };
        let scrolling = self
            .scrolled_at
            .is_some_and(|t| t.elapsed() < SCROLL_LOCK && self.inspector_overflow > 0.0);
        match self.hovered {
            Some(HitTarget::Canvas | HitTarget::SplitDivider) => {
                self.zoom_by(1.18_f32.powf(-dy), Some(self.pointer));
            }
            Some(HitTarget::FilmstripArea | HitTarget::FilmstripItem(_)) => {
                self.filmstrip_scroll = (self.filmstrip_scroll + along * 118.0)
                    .clamp(0.0, self.filmstrip_overflow.max(0.0));
            }
            Some(HitTarget::Slider(id)) if !scrolling => {
                self.scroll_carry -= dy;
                let whole = self.scroll_carry.trunc();
                if whole == 0.0 {
                    return HostAction::None;
                }
                self.scroll_carry -= whole;
                self.nudge_slider(id, whole);
            }
            _ if self.show_export_modal || self.show_shortcuts => return HostAction::None,
            _ if self.pointer[0] >= self.canvas_area.right() => {
                self.scrolled_at = Some(Instant::now());
                self.scroll_inspector(dy * 56.0);
            }
            _ => return HostAction::None,
        }
        REDRAW
    }

    // --- Text ---

    fn start_text(&mut self, target: TextTarget, text: String) {
        self.text_edit = Some(TextEdit {
            target,
            text,
            fresh: true,
        });
    }

    fn click_text(&mut self, target: TextTarget, double: bool) -> HostAction {
        if let Some(e) = &mut self.text_edit
            && e.target == target
        {
            e.fresh = double;
            return REDRAW;
        }
        let text = match target {
            TextTarget::Slider(id) => self.format_slider(id),
            TextTarget::PresetName(i) => self.user_presets[i].name.clone(),
            TextTarget::VersionName(i) => self.versions[i].name.clone(),
            TextTarget::MaskName(i) => self.recipe.masks[i].name.clone(),
            TextTarget::ExportTemplate => self.export_options.name_template.clone(),
            TextTarget::ExportEdge => match self.export_options.max_long_edge {
                Some(e) => e.to_string(),
                None => String::new(),
            },
        };
        self.start_text(target, text);
        if !matches!(target, TextTarget::ExportEdge)
            && let Some(e) = &mut self.text_edit
        {
            e.fresh = false;
        }
        REDRAW
    }

    /// Typed text; ignored unless a field is being edited.
    pub fn on_text(&mut self, typed: &str) -> HostAction {
        let Some(e) = &mut self.text_edit else {
            return HostAction::None;
        };
        let numeric = matches!(e.target, TextTarget::Slider(_) | TextTarget::ExportEdge);
        for c in typed.chars().filter(|c| !c.is_control()) {
            if numeric && !(c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | ',')) {
                continue;
            }
            if std::mem::take(&mut e.fresh) {
                e.text.clear();
            }
            if e.text.chars().count() < 64 {
                e.text.push(c);
            }
        }
        REDRAW
    }

    pub fn commit_text(&mut self) {
        let Some(TextEdit { target, text, .. }) = self.text_edit.take() else {
            return;
        };
        let text = text.trim();
        match target {
            TextTarget::Slider(id) => {
                let Ok(v) = text.replace(',', ".").parse::<f32>() else {
                    return;
                };
                let kelvin = self.is_raw && id == SliderId::Temp;
                let v = if kelvin {
                    (v.clamp(1500.0, 20_000.0) / 5500.0).log2() / 1.45 * 100.0
                } else {
                    v
                };
                self.set_slider(id, v);
            }
            TextTarget::PresetName(i) => self.rename_user_preset(i, text),
            TextTarget::VersionName(i) => {
                if let Some(v) = self.versions.get_mut(i).filter(|_| !text.is_empty()) {
                    v.name = text.to_string();
                    self.mark_unsaved();
                }
            }
            TextTarget::MaskName(i) => {
                if !text.is_empty() {
                    self.edit(|r| {
                        if let Some(m) = r.masks.get_mut(i) {
                            m.name = text.to_string();
                        }
                    });
                }
            }
            TextTarget::ExportTemplate => {
                self.export_options.name_template = if text.is_empty() {
                    "{name}".to_string()
                } else {
                    text.to_string()
                };
            }
            TextTarget::ExportEdge => {
                self.export_options.max_long_edge =
                    text.parse::<u32>().ok().map(|v| v.clamp(16, 60_000));
            }
        }
    }

    // --- Keyboard ---

    pub fn set_modifiers(&mut self, m: Modifiers) -> HostAction {
        let alt = self.alt_held != m.alt;
        self.ctrl_held = m.ctrl;
        self.shift_held = m.shift;
        self.alt_held = m.alt;
        if !alt {
            return HostAction::None;
        }
        if matches!(self.drag, Some(ActiveDrag::Slider { .. })) {
            self.invalidate(false);
        }
        REDRAW
    }

    pub fn on_focus_lost(&mut self) {
        self.finish_drag();
        self.space_held = false;
        self.set_modifiers(Modifiers::default());
        if self.before_pressed.take().is_some() && self.show_before {
            self.show_before = false;
            self.invalidate(false);
        }
        self.flush_save();
    }

    pub fn on_key_up(&mut self, key: Key) -> HostAction {
        match key {
            Key::Space => {
                self.space_held = false;
                REDRAW
            }
            Key::Char('\\') => {
                let held = self
                    .before_pressed
                    .take()
                    .is_some_and(|t| t.elapsed() > HOLD);
                if held && self.show_before {
                    self.show_before = false;
                    self.invalidate(false);
                }
                REDRAW
            }
            _ => HostAction::None,
        }
    }

    /// Ends the session: commits edits and saves, unless an export still needs the app.
    pub fn request_quit(&mut self) -> HostAction {
        self.commit_text();
        self.finish_drag();
        self.flush_save();
        if self.export_run.is_some() && !self.quit_armed {
            self.quit_armed = true;
            self.set_toast("Still exporting. Close again to stop it");
            return REDRAW;
        }
        HostAction::Quit
    }

    fn escape(&mut self) -> HostAction {
        if self.text_edit.take().is_some() || self.cancel_drag() {
        } else if self.show_export_modal || self.show_shortcuts {
            self.show_export_modal = false;
            self.show_shortcuts = false;
        } else if self.picker.is_some() || self.tat.is_some() || self.place_pending {
            self.picker = None;
            self.tat = None;
            self.place_pending = false;
        } else if self.error_message.take().is_some() {
        } else if self.active_tool == ToolCategory::Crop {
            self.cancel_crop();
        } else if self.show_before || self.split_wipe.is_some() {
            self.show_before = false;
            self.split_wipe = None;
            self.invalidate(false);
        } else if matches!(self.active_tool, ToolCategory::Masking | ToolCategory::Heal) {
            self.enter_tool(ToolCategory::Light);
        } else {
            return self.request_quit();
        }
        REDRAW
    }

    pub fn on_key_down(&mut self, key: Key, mods: Modifiers, repeat: bool) -> HostAction {
        self.set_modifiers(mods);
        if self.text_edit.is_some() && !(mods.ctrl && key == Key::Char('w')) {
            match key {
                Key::Escape => return self.escape(),
                Key::Enter | Key::Tab => self.commit_text(),
                Key::Backspace | Key::Delete => {
                    if let Some(e) = &mut self.text_edit {
                        if std::mem::take(&mut e.fresh) {
                            e.text.clear();
                        } else {
                            e.text.pop();
                        }
                    }
                }
                _ => return HostAction::None,
            }
            return REDRAW;
        }
        if key == Key::Escape {
            return if repeat {
                HostAction::None
            } else {
                self.escape()
            };
        }
        if self.show_export_modal || self.show_shortcuts {
            return self.modal_key(key, mods);
        }
        let repeats = mods.ctrl && matches!(key, Key::Char('z' | 'y' | '+' | '=' | '-'))
            || matches!(
                key,
                Key::Left | Key::Right | Key::Up | Key::Down | Key::Char('[' | ']' | '{' | '}')
            );
        if repeat && !repeats {
            return HostAction::None;
        }
        match key {
            Key::Char(c) if mods.ctrl => self.ctrl_key(c, mods.shift),
            Key::Char(c) => self.plain_key(c, mods.shift),
            _ => self.special_key(key, mods),
        }
    }

    fn modal_key(&mut self, key: Key, mods: Modifiers) -> HostAction {
        match key {
            Key::Enter if self.show_export_modal => {
                self.press(Area::default(), HitTarget::ExportConfirm, false)
            }
            Key::Char('w') if mods.ctrl => self.request_quit(),
            Key::Char('?') if self.show_shortcuts => {
                self.show_shortcuts = false;
                REDRAW
            }
            Key::Char('e') if mods.ctrl && mods.shift => {
                self.show_export_modal = false;
                REDRAW
            }
            _ => HostAction::None,
        }
    }

    fn ctrl_key(&mut self, c: char, shift: bool) -> HostAction {
        match (c, shift) {
            ('o', true) => return HostAction::Dialog(Dialog::OpenFolder),
            ('o', false) => return HostAction::Dialog(Dialog::OpenImage),
            ('w' | 'q', _) => return self.request_quit(),
            ('e', _) => self.show_export(),
            ('z', false) => {
                self.undo();
            }
            ('z', true) | ('y', _) => {
                self.redo();
            }
            ('c', true) => self.copy_settings(),
            ('v', true) => self.paste_settings(),
            ('0', _) => self.viewport.reset_fit(),
            ('1', _) => {
                self.viewport.reset_fit();
                self.toggle_zoom();
            }
            ('+' | '=', _) => self.zoom_by(1.25, None),
            ('-' | '_', _) => self.zoom_by(0.8, None),
            _ => return HostAction::None,
        }
        REDRAW
    }

    fn plain_key(&mut self, c: char, shift: bool) -> HostAction {
        let masking = self.active_tool == ToolCategory::Masking;
        match c {
            'o' if masking && shift => {
                self.mask_alpha = !self.mask_alpha;
                self.show_overlay = true;
                self.invalidate(false);
            }
            'o' if masking => self.toggle_overlay(),
            'o' => return HostAction::Dialog(Dialog::OpenImage),
            '\\' => {
                self.toggle_before();
                self.before_pressed = self.show_before.then(Instant::now);
            }
            'y' => self.toggle_split(),
            'j' => self.toggle_clipping(),
            'c' => self.enter_tool(ToolCategory::Crop),
            'm' => self.enter_tool(ToolCategory::Masking),
            'h' => self.enter_tool(ToolCategory::Heal),
            'l' => self.enter_tool(ToolCategory::Lut),
            'w' => {
                self.enter_tool(ToolCategory::Color);
                self.toggle_picker(Picker::WhiteBalance);
            }
            'b' => self.cycle_mat(),
            'z' => self.toggle_zoom(),
            '+' | '=' => self.zoom_by(1.25, None),
            '-' => self.zoom_by(0.8, None),
            '0'..='5' => self.set_current_rating(c as u8 - b'0'),
            'p' => self.set_current_flag(1),
            'x' => self.set_current_flag(-1),
            'u' => self.set_current_flag(0),
            'f' => self.show_filmstrip = !self.show_filmstrip,
            'r' if shift => self.restore_original_version(),
            '?' => self.show_shortcuts = true,
            '[' | '{' | ']' | '}' => {
                let feather = shift || matches!(c, '{' | '}');
                if !self.step_brush(matches!(c, ']' | '}'), feather) {
                    return HostAction::None;
                }
            }
            _ => return HostAction::None,
        }
        REDRAW
    }

    fn special_key(&mut self, key: Key, mods: Modifiers) -> HostAction {
        match key {
            Key::Tab => {
                self.show_inspector = !self.show_inspector;
                self.text_edit = None;
            }
            Key::Space => self.space_held = true,
            Key::Enter if self.active_tool == ToolCategory::Crop => {
                self.enter_tool(ToolCategory::Light);
            }
            Key::Left | Key::Right => {
                if !self.navigate_filmstrip(if key == Key::Left { -1 } else { 1 }) {
                    return HostAction::None;
                }
            }
            Key::Up | Key::Down => {
                let Some(HitTarget::Slider(id)) = self.hovered else {
                    return HostAction::None;
                };
                let k = if mods.shift { 5.0 } else { 1.0 };
                self.nudge_slider(id, if key == Key::Up { k } else { -k });
            }
            Key::Delete | Key::Backspace => {
                if let Some(i) = self.selected_curve_pt {
                    self.remove_curve_point(i);
                } else if !self.delete_selected() {
                    return HostAction::None;
                }
            }
            _ => return HostAction::None,
        }
        REDRAW
    }

    // --- Cursor ---

    pub fn cursor(&self) -> CursorKind {
        match &self.drag {
            Some(ActiveDrag::Pan { .. } | ActiveDrag::HealTarget { .. }) => {
                return CursorKind::Grabbing;
            }
            Some(ActiveDrag::Mask { handle, .. }) if *handle != MaskHandle::Place => {
                return CursorKind::Grabbing;
            }
            Some(ActiveDrag::SplitWipe) => return CursorKind::ResizeH,
            _ => {}
        }
        match self.hovered {
            Some(HitTarget::Canvas) => self.canvas_cursor(),
            Some(HitTarget::SplitDivider | HitTarget::CurveSplit(_)) => CursorKind::ResizeH,
            Some(HitTarget::EditText(_) | HitTarget::SliderValue(_)) => CursorKind::Text,
            Some(HitTarget::CurveCanvas) => CursorKind::Crosshair,
            None
            | Some(
                HitTarget::Inspector
                | HitTarget::FilmstripArea
                | HitTarget::ModalBody
                | HitTarget::CloseModal
                | HitTarget::SliderLabel(_),
            ) => CursorKind::Default,
            _ => CursorKind::Pointer,
        }
    }
}

fn curve_xy(graph: Area, x: f32, y: f32) -> (f32, f32) {
    (
        ((x - graph.x) / graph.w.max(1.0)).clamp(0.0, 1.0),
        ((graph.bottom() - y) / graph.h.max(1.0)).clamp(0.0, 1.0),
    )
}

/// Hue in degrees and saturation `0..=100` of a point on a color wheel.
fn wheel_polar(disc: Area, x: f32, y: f32) -> (f32, f32) {
    let (dx, dy) = (x - disc.cx(), y - disc.cy());
    let hue = (-dy).atan2(dx).to_degrees().rem_euclid(360.0);
    let sat = dx.hypot(dy) / (disc.w * 0.5).max(1.0) * 100.0;
    (hue, sat.min(100.0))
}
