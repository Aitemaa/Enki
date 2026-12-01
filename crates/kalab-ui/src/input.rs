//! Platform-agnostic pointer & keyboard controller for `DarkroomState`.

use std::time::{Duration, Instant};

use kalab_core::curve::ToneCurveParams;
use kalab_core::recipe::{
    ColorGradingParams, ColorParams, ColorWheel, CropRect, EffectsParams, GeometryParams,
    HslParams, LightParams,
};

use crate::ToolCategory;
use crate::state::{
    ActiveDrag, ColorSubTab, CurveMode, DarkroomState, ExportScope, GradingViewMode, HitTarget,
    HostAction, LightSubTab,
};

/// Normalized key enum emitted by native Win32 and Wayland backends.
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
    Plus,
    Minus,
    Zero,
    Backspace,
}

/// Keyboard modifier flags.
#[derive(Debug, Clone, Copy, Default)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// Mouse button identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

impl DarkroomState {
    pub fn on_pointer_move(&mut self, lx: f32, ly: f32) -> HostAction {
        self.pointer_x = lx;
        self.pointer_y = ly;

        if let Some(drag) = self.drag {
            match drag {
                ActiveDrag::Slider {
                    id,
                    track_x,
                    track_w,
                    start_x,
                    start_val,
                } => {
                    let new_val = if self.shift_held {
                        let s = id.spec();
                        let delta_norm = (lx - start_x) / track_w.max(1.0) * 0.15;
                        (start_val + delta_norm * (s.max - s.min)).clamp(s.min, s.max)
                    } else {
                        let norm = ((lx - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                        id.norm_to_value(norm)
                    };
                    id.set(&mut self.recipe, new_val);
                    self.rerender_preview(true);
                    return HostAction::Redraw;
                }
                ActiveDrag::CurvePoint {
                    channel,
                    index,
                    graph_x,
                    graph_y,
                    graph_w,
                    graph_h,
                } => {
                    let nx = ((lx - graph_x) / graph_w.max(1.0)).clamp(0.0, 1.0);
                    let ny = (1.0 - (ly - graph_y) / graph_h.max(1.0)).clamp(0.0, 1.0);
                    self.recipe.curves.move_point(channel, index, nx, ny);
                    self.rerender_preview(true);
                    return HostAction::Redraw;
                }
                ActiveDrag::GradingWheel {
                    kind,
                    cx,
                    cy,
                    radius,
                    locked_hue,
                    locked_sat,
                } => {
                    let dx = lx - cx;
                    let dy = ly - cy;
                    let raw_hue = (-dy).atan2(dx).to_degrees().rem_euclid(360.0);
                    let raw_sat =
                        (((dx * dx + dy * dy).sqrt() / radius.max(1.0)).clamp(0.0, 1.0)) * 100.0;
                    let w = self.recipe.grading.wheel_mut(kind);
                    if self.shift_held {
                        w.hue = locked_hue;
                        w.sat = raw_sat;
                    } else if self.ctrl_held {
                        w.hue = raw_hue;
                        w.sat = locked_sat.max(12.0);
                    } else {
                        w.hue = raw_hue;
                        w.sat = raw_sat;
                    }
                    self.rerender_preview(true);
                    return HostAction::Redraw;
                }
                ActiveDrag::ExportQuality { track_x, track_w } => {
                    let norm = ((lx - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                    self.export_options.quality = (50.0 + norm * 50.0).round() as u8;
                    return HostAction::Redraw;
                }
                ActiveDrag::SplitWipe { img_x, img_w } => {
                    let t = ((lx - img_x) / img_w.max(1.0)).clamp(0.05, 0.95);
                    self.split_wipe = Some(t);
                    return HostAction::Redraw;
                }
                ActiveDrag::Pan { last_x, last_y } => {
                    self.viewport.pan_x += lx - last_x;
                    self.viewport.pan_y += ly - last_y;
                    self.drag = Some(ActiveDrag::Pan {
                        last_x: lx,
                        last_y: ly,
                    });
                    return HostAction::Redraw;
                }
            }
        }

        let prev = self.hovered;
        self.hovered = self.hit_test(lx, ly).map(|r| r.target);
        if self.hovered != prev {
            HostAction::Redraw
        } else {
            HostAction::None
        }
    }

    pub fn on_pointer_down(&mut self, button: MouseButton, lx: f32, ly: f32) -> HostAction {
        self.pointer_x = lx;
        self.pointer_y = ly;

        if button == MouseButton::Middle {
            self.drag = Some(ActiveDrag::Pan {
                last_x: lx,
                last_y: ly,
            });
            return HostAction::None;
        }

        // Right-click on the Tone Curve removes the nearest control point.
        if button == MouseButton::Right {
            if let Some(region) = self.hit_test(lx, ly)
                && region.target == HitTarget::CurveCanvas
                && let CurveMode::Point(ch) = self.curve_mode
            {
                let (gx, gy, gw, gh) = curve_inner_rect(region);
                if let Some(idx) = self.find_nearest_curve_point(ch, gx, gy, gw, gh, lx, ly, 16.0) {
                    let before = self.recipe.clone();
                    self.recipe.curves.remove_point(ch, idx);
                    self.selected_curve_pt = None;
                    self.history.push_snapshot(before, &self.recipe);
                    self.rerender_preview(false);
                    self.persist_recipe_quietly();
                    return HostAction::Redraw;
                }
            }
            return HostAction::None;
        }

        if button != MouseButton::Left {
            return HostAction::None;
        }

        let Some(region) = self.hit_test(lx, ly) else {
            return HostAction::None;
        };

        let now = Instant::now();
        let is_double = self
            .last_click_time
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(340))
            && self.last_click_target == Some(region.target);
        self.last_click_time = Some(now);
        self.last_click_target = Some(region.target);

        match region.target {
            HitTarget::TopOpen => HostAction::OpenImageDialog,
            HitTarget::TopZoomToggle => {
                if let Some(ref frame) = self.preview {
                    let (_, _, cw, ch) = self.last_canvas_rect;
                    self.viewport
                        .toggle_100(cw, ch, frame.width as f32, frame.height as f32);
                }
                HostAction::Redraw
            }
            HitTarget::TopBeforeAfter => {
                self.show_before = !self.show_before;
                if self.show_before {
                    self.split_wipe = None;
                }
                self.rerender_preview(false);
                HostAction::Redraw
            }
            HitTarget::TopSplitWipe => {
                self.split_wipe = if self.split_wipe.is_some() {
                    None
                } else {
                    self.show_before = false;
                    Some(0.5)
                };
                self.rerender_preview(false);
                HostAction::Redraw
            }
            HitTarget::TopClipping => {
                self.show_clipping = !self.show_clipping;
                self.rerender_preview(false);
                HostAction::Redraw
            }
            HitTarget::TopUndo => {
                if self.history.undo(&mut self.recipe) {
                    self.restore_lut_from_recipe();
                    self.rerender_preview(false);
                    self.persist_recipe_quietly();
                }
                HostAction::Redraw
            }
            HitTarget::TopRedo => {
                if self.history.redo(&mut self.recipe) {
                    self.restore_lut_from_recipe();
                    self.rerender_preview(false);
                    self.persist_recipe_quietly();
                }
                HostAction::Redraw
            }
            HitTarget::TopExport => {
                self.show_shortcuts = false;
                self.show_export_modal = !self.show_export_modal;
                HostAction::Redraw
            }
            HitTarget::TopHelp => {
                self.show_export_modal = false;
                self.show_shortcuts = !self.show_shortcuts;
                HostAction::Redraw
            }
            HitTarget::ToolRail(cat) => {
                let was_crop = self.active_tool == ToolCategory::Crop;
                self.active_tool = cat;
                self.show_inspector = true;
                if was_crop != (cat == ToolCategory::Crop) {
                    self.rerender_preview(false);
                }
                HostAction::Redraw
            }
            HitTarget::HistogramToggleClip => {
                self.show_clipping = !self.show_clipping;
                self.rerender_preview(false);
                HostAction::Redraw
            }
            HitTarget::ResetActivePanel => {
                self.reset_active_panel();
                HostAction::Redraw
            }
            HitTarget::Slider(id) => {
                if is_double {
                    let before = self.recipe.clone();
                    id.set(&mut self.recipe, id.spec().default);
                    self.history.push_snapshot(before, &self.recipe);
                    self.rerender_preview(false);
                    self.persist_recipe_quietly();
                    return HostAction::Redraw;
                }
                let track_x = region.x;
                let track_w = region.w;
                let start_val = id.get(&self.recipe);
                self.history.begin_transaction(&self.recipe);
                let norm = ((lx - track_x) / track_w.max(1.0)).clamp(0.0, 1.0);
                id.set(&mut self.recipe, id.norm_to_value(norm));
                self.drag = Some(ActiveDrag::Slider {
                    id,
                    track_x,
                    track_w,
                    start_x: lx,
                    start_val,
                });
                self.rerender_preview(true);
                HostAction::Redraw
            }
            HitTarget::LightSubTab(tab) => {
                self.light_subtab = tab;
                HostAction::Redraw
            }
            HitTarget::CurveMode(mode) => {
                self.curve_mode = mode;
                self.selected_curve_pt = None;
                HostAction::Redraw
            }
            HitTarget::CurveCanvas => {
                let CurveMode::Point(ch) = self.curve_mode else {
                    return HostAction::None;
                };
                let (gx, gy, gw, gh) = curve_inner_rect(region);
                if let Some(existing) =
                    self.find_nearest_curve_point(ch, gx, gy, gw, gh, lx, ly, 12.0)
                {
                    if is_double {
                        let before = self.recipe.clone();
                        self.recipe.curves.remove_point(ch, existing);
                        self.selected_curve_pt = None;
                        self.history.push_snapshot(before, &self.recipe);
                        self.rerender_preview(false);
                        self.persist_recipe_quietly();
                        return HostAction::Redraw;
                    }
                    self.selected_curve_pt = Some(existing);
                    self.history.begin_transaction(&self.recipe);
                    self.drag = Some(ActiveDrag::CurvePoint {
                        channel: ch,
                        index: existing,
                        graph_x: gx,
                        graph_y: gy,
                        graph_w: gw,
                        graph_h: gh,
                    });
                    return HostAction::Redraw;
                }
                // Insert new control point and begin dragging immediately.
                let nx = ((lx - gx) / gw.max(1.0)).clamp(0.0, 1.0);
                let ny = (1.0 - (ly - gy) / gh.max(1.0)).clamp(0.0, 1.0);
                self.history.begin_transaction(&self.recipe);
                let idx = self.recipe.curves.insert_point(ch, nx, ny);
                self.selected_curve_pt = Some(idx);
                self.drag = Some(ActiveDrag::CurvePoint {
                    channel: ch,
                    index: idx,
                    graph_x: gx,
                    graph_y: gy,
                    graph_w: gw,
                    graph_h: gh,
                });
                self.rerender_preview(true);
                HostAction::Redraw
            }
            HitTarget::CurvePreset(preset) => {
                self.apply_curve_preset(preset);
                HostAction::Redraw
            }
            HitTarget::ColorSubTab(tab) => {
                self.color_subtab = tab;
                HostAction::Redraw
            }
            HitTarget::GradingView(mode) => {
                self.grading_view = mode;
                if let GradingViewMode::Single(kind) = mode {
                    self.active_grading_wheel = kind;
                }
                HostAction::Redraw
            }
            HitTarget::GradingWheel(kind) => {
                self.active_grading_wheel = kind;
                if is_double {
                    let before = self.recipe.clone();
                    *self.recipe.grading.wheel_mut(kind) = ColorWheel::default();
                    self.history.push_snapshot(before, &self.recipe);
                    self.rerender_preview(false);
                    self.persist_recipe_quietly();
                    return HostAction::Redraw;
                }
                let cx = region.x + region.w * 0.5;
                let cy = region.y + region.h * 0.5;
                let radius = (region.w.min(region.h) * 0.5).max(12.0);
                let prev = self.recipe.grading.wheel(kind);
                let dx = lx - cx;
                let dy = ly - cy;
                let raw_hue = (-dy).atan2(dx).to_degrees().rem_euclid(360.0);
                let raw_sat = (((dx * dx + dy * dy).sqrt() / radius).clamp(0.0, 1.0)) * 100.0;
                self.history.begin_transaction(&self.recipe);
                let w = self.recipe.grading.wheel_mut(kind);
                if self.shift_held {
                    w.sat = raw_sat;
                } else if self.ctrl_held {
                    w.hue = raw_hue;
                    w.sat = prev.sat.max(12.0);
                } else {
                    w.hue = raw_hue;
                    w.sat = raw_sat;
                }
                self.drag = Some(ActiveDrag::GradingWheel {
                    kind,
                    cx,
                    cy,
                    radius,
                    locked_hue: prev.hue,
                    locked_sat: prev.sat,
                });
                self.rerender_preview(true);
                HostAction::Redraw
            }
            HitTarget::HslChannel(ch) => {
                self.selected_hsl = ch;
                HostAction::Redraw
            }
            HitTarget::HslBwToggle => {
                let before = self.recipe.clone();
                self.recipe.hsl.bw_mix = !self.recipe.hsl.bw_mix;
                self.history.push_snapshot(before, &self.recipe);
                self.rerender_preview(false);
                self.persist_recipe_quietly();
                HostAction::Redraw
            }
            HitTarget::LutNone => {
                self.clear_lut();
                HostAction::Redraw
            }
            HitTarget::LutBuiltin(kind) => {
                self.apply_builtin_lut(kind);
                HostAction::Redraw
            }
            HitTarget::LutLoadCube => HostAction::OpenLutDialog,
            HitTarget::LutBakeCube => HostAction::BakeLutSaveDialog,
            HitTarget::LutPlacement(placement) => {
                let before = self.recipe.clone();
                self.recipe.lut.placement = placement;
                self.history.push_snapshot(before, &self.recipe);
                self.rerender_preview(false);
                self.persist_recipe_quietly();
                HostAction::Redraw
            }
            HitTarget::AspectPreset(preset) => {
                self.apply_aspect_preset(preset);
                HostAction::Redraw
            }
            HitTarget::RotateCcw => {
                let before = self.recipe.clone();
                self.recipe.geometry.rotate_90 = (self.recipe.geometry.rotate_90 + 3) % 4;
                self.history.push_snapshot(before, &self.recipe);
                self.rerender_preview(false);
                self.persist_recipe_quietly();
                HostAction::Redraw
            }
            HitTarget::RotateCw => {
                let before = self.recipe.clone();
                self.recipe.geometry.rotate_90 = (self.recipe.geometry.rotate_90 + 1) % 4;
                self.history.push_snapshot(before, &self.recipe);
                self.rerender_preview(false);
                self.persist_recipe_quietly();
                HostAction::Redraw
            }
            HitTarget::FlipH => {
                let before = self.recipe.clone();
                self.recipe.geometry.flip_h = !self.recipe.geometry.flip_h;
                self.history.push_snapshot(before, &self.recipe);
                self.rerender_preview(false);
                self.persist_recipe_quietly();
                HostAction::Redraw
            }
            HitTarget::FlipV => {
                let before = self.recipe.clone();
                self.recipe.geometry.flip_v = !self.recipe.geometry.flip_v;
                self.history.push_snapshot(before, &self.recipe);
                self.rerender_preview(false);
                self.persist_recipe_quietly();
                HostAction::Redraw
            }
            HitTarget::ResetCrop => {
                let before = self.recipe.clone();
                self.recipe.geometry = GeometryParams::default();
                self.history.push_snapshot(before, &self.recipe);
                self.rerender_preview(false);
                self.persist_recipe_quietly();
                HostAction::Redraw
            }
            HitTarget::AutoTone => {
                self.apply_auto_tone();
                HostAction::Redraw
            }
            HitTarget::AutoWb => {
                self.apply_auto_wb();
                HostAction::Redraw
            }
            HitTarget::CopySettings => {
                self.copy_settings();
                HostAction::Redraw
            }
            HitTarget::PasteSettings => {
                self.paste_settings();
                HostAction::Redraw
            }
            HitTarget::CopyMaskToggle(field) => {
                field.toggle(&mut self.copy_mask);
                HostAction::Redraw
            }
            HitTarget::SaveUserPreset => {
                self.save_current_as_user_preset();
                HostAction::Redraw
            }
            HitTarget::ApplyBuiltinPreset(idx) => {
                if let Some(preset) = self.builtin_presets.get(idx).cloned() {
                    self.apply_preset(&preset);
                }
                HostAction::Redraw
            }
            HitTarget::ApplyUserPreset(idx) => {
                if let Some(preset) = self.user_presets.get(idx).cloned() {
                    self.apply_preset(&preset);
                }
                HostAction::Redraw
            }
            HitTarget::DeleteUserPreset(idx) => {
                self.delete_user_preset_at(idx);
                HostAction::Redraw
            }
            HitTarget::SaveVersionSnapshot => {
                self.save_named_version();
                HostAction::Redraw
            }
            HitTarget::RestoreOriginalVersion => {
                self.restore_original_version();
                HostAction::Redraw
            }
            HitTarget::RestoreVersion(idx) => {
                self.restore_version(idx);
                HostAction::Redraw
            }
            HitTarget::DeleteVersion(idx) => {
                self.delete_version(idx);
                HostAction::Redraw
            }
            HitTarget::FilmstripItem(idx) => {
                if let Some(item) = self.filmstrip.get(idx) {
                    let path = item.path.clone();
                    if path.exists() {
                        let _ = self.open_path(&path);
                    } else {
                        self.filmstrip_index = Some(idx);
                    }
                }
                HostAction::Redraw
            }
            HitTarget::FilmstripArea => HostAction::None,
            HitTarget::SplitDivider => {
                let (ix, _, iw, _) = self.last_image_rect;
                self.drag = Some(ActiveDrag::SplitWipe {
                    img_x: ix,
                    img_w: iw,
                });
                HostAction::Redraw
            }
            HitTarget::Canvas => {
                if self.working.is_none() {
                    return HostAction::OpenImageDialog;
                }
                if is_double {
                    if let Some(ref frame) = self.preview {
                        let (_, _, cw, ch) = self.last_canvas_rect;
                        self.viewport
                            .toggle_100(cw, ch, frame.width as f32, frame.height as f32);
                    }
                    return HostAction::Redraw;
                }
                if self.space_held || !self.viewport.fit {
                    self.drag = Some(ActiveDrag::Pan {
                        last_x: lx,
                        last_y: ly,
                    });
                }
                HostAction::None
            }
            HitTarget::ExportScope(scope) => {
                self.export_scope = scope;
                HostAction::Redraw
            }
            HitTarget::ExportFormat(fmt) => {
                self.export_options.format = fmt;
                HostAction::Redraw
            }
            HitTarget::ExportLongEdge(limit) => {
                self.export_options.max_long_edge = limit;
                HostAction::Redraw
            }
            HitTarget::ExportQualitySlider => {
                let norm = ((lx - region.x) / region.w.max(1.0)).clamp(0.0, 1.0);
                self.export_options.quality = (50.0 + norm * 50.0).round() as u8;
                self.drag = Some(ActiveDrag::ExportQuality {
                    track_x: region.x,
                    track_w: region.w,
                });
                HostAction::Redraw
            }
            HitTarget::ExportConfirm => match self.export_scope {
                ExportScope::CurrentPhoto => HostAction::ExportSaveDialog,
                ExportScope::AllInFolder | ExportScope::PickedOnly => {
                    HostAction::BatchExportDirDialog
                }
            },
            HitTarget::CloseModal => {
                self.show_export_modal = false;
                self.show_shortcuts = false;
                HostAction::Redraw
            }
        }
    }

    pub fn on_pointer_up(&mut self, button: MouseButton) -> HostAction {
        if (button == MouseButton::Left || button == MouseButton::Middle)
            && let Some(drag) = self.drag.take()
        {
            if matches!(
                drag,
                ActiveDrag::Slider { .. }
                    | ActiveDrag::CurvePoint { .. }
                    | ActiveDrag::GradingWheel { .. }
            ) {
                self.history.commit_transaction(&self.recipe);
                // Refine from fast-drag mip to crisp full proxy on release!
                self.rerender_preview(false);
                self.persist_recipe_quietly();
            }
            return HostAction::Redraw;
        }
        HostAction::None
    }

    pub fn on_scroll(&mut self, delta_y: f32) -> HostAction {
        if delta_y.abs() < 1e-4 {
            return HostAction::None;
        }
        // Horizontal scroll over the filmstrip.
        if matches!(
            self.hovered,
            Some(HitTarget::FilmstripArea | HitTarget::FilmstripItem(_))
        ) {
            let max_scroll = ((self.filmstrip.len() as f32) * 112.0 - 400.0).max(0.0);
            self.filmstrip_scroll = (self.filmstrip_scroll + delta_y * 48.0).clamp(0.0, max_scroll);
            return HostAction::Redraw;
        }
        // Scrolling over a slider nudges its value by one step.
        if let Some(HitTarget::Slider(id)) = self.hovered {
            let before = self.recipe.clone();
            let s = id.spec();
            let dir = if delta_y > 0.0 { -1.0 } else { 1.0 };
            let step = if self.shift_held {
                s.step * 0.25
            } else {
                s.step
            };
            let next = id.get(&self.recipe) + dir * step;
            id.set(&mut self.recipe, next);
            self.history.push_snapshot(before, &self.recipe);
            self.rerender_preview(false);
            self.persist_recipe_quietly();
            return HostAction::Redraw;
        }

        // Otherwise zoom canvas around cursor.
        if let Some(ref frame) = self.preview {
            let (cx, cy, cw, ch) = self.last_canvas_rect;
            if self.pointer_x >= cx
                && self.pointer_x <= cx + cw
                && self.pointer_y >= cy
                && self.pointer_y <= cy + ch
            {
                let factor = if delta_y < 0.0 { 1.15 } else { 1.0 / 1.15 };
                self.viewport.zoom_at(
                    factor,
                    self.pointer_x - cx,
                    self.pointer_y - cy,
                    cw,
                    ch,
                    frame.width as f32,
                    frame.height as f32,
                );
                return HostAction::Redraw;
            }
        }
        HostAction::None
    }

    pub fn on_key_down(&mut self, key: Key, mods: Modifiers) -> HostAction {
        self.ctrl_held = mods.ctrl;
        self.shift_held = mods.shift;

        if key == Key::Space {
            self.space_held = true;
            return HostAction::None;
        }

        match (key, mods.ctrl, mods.shift) {
            (Key::Escape, _, _) => {
                if self.show_export_modal || self.show_shortcuts {
                    self.show_export_modal = false;
                    self.show_shortcuts = false;
                    return HostAction::Redraw;
                }
                if self.active_tool == ToolCategory::Crop {
                    self.active_tool = ToolCategory::Light;
                    self.rerender_preview(false);
                    return HostAction::Redraw;
                }
                HostAction::Quit
            }
            (Key::Char('w') | Key::Char('W'), true, _) => HostAction::Quit,
            (Key::Char('o') | Key::Char('O'), true, _) => HostAction::OpenImageDialog,
            (Key::Char('c') | Key::Char('C'), true, true) => {
                self.copy_settings();
                HostAction::Redraw
            }
            (Key::Char('v') | Key::Char('V'), true, true) => {
                self.paste_settings();
                HostAction::Redraw
            }
            (Key::Char('e') | Key::Char('E'), true, true) => {
                self.show_shortcuts = false;
                self.show_export_modal = !self.show_export_modal;
                HostAction::Redraw
            }
            (Key::Char('z') | Key::Char('Z'), true, false) => {
                if self.history.undo(&mut self.recipe) {
                    self.restore_lut_from_recipe();
                    self.rerender_preview(false);
                    self.persist_recipe_quietly();
                }
                HostAction::Redraw
            }
            (Key::Char('z') | Key::Char('Z'), true, true) | (Key::Char('y'), true, false) => {
                if self.history.redo(&mut self.recipe) {
                    self.restore_lut_from_recipe();
                    self.rerender_preview(false);
                    self.persist_recipe_quietly();
                }
                HostAction::Redraw
            }
            (Key::Zero, true, _) => {
                self.viewport.reset_fit();
                HostAction::Redraw
            }
            (Key::Plus, true, _) => {
                if let Some(ref frame) = self.preview {
                    let (_, _, cw, ch) = self.last_canvas_rect;
                    self.viewport.zoom_at(
                        1.25,
                        cw * 0.5,
                        ch * 0.5,
                        cw,
                        ch,
                        frame.width as f32,
                        frame.height as f32,
                    );
                }
                HostAction::Redraw
            }
            (Key::Minus, true, _) => {
                if let Some(ref frame) = self.preview {
                    let (_, _, cw, ch) = self.last_canvas_rect;
                    self.viewport.zoom_at(
                        0.8,
                        cw * 0.5,
                        ch * 0.5,
                        cw,
                        ch,
                        frame.width as f32,
                        frame.height as f32,
                    );
                }
                HostAction::Redraw
            }
            (Key::Char('r') | Key::Char('R'), false, true) => {
                let before = self.recipe.clone();
                self.recipe = Default::default();
                self.active_lut = None;
                self.active_preset_id = None;
                self.history.push_snapshot(before, &self.recipe);
                self.rerender_preview(false);
                self.persist_recipe_quietly();
                self.set_toast("Reset all edits");
                HostAction::Redraw
            }
            (Key::Char('\\'), false, _) => {
                self.show_before = !self.show_before;
                if self.show_before {
                    self.split_wipe = None;
                }
                self.rerender_preview(false);
                HostAction::Redraw
            }
            (Key::Char('y') | Key::Char('Y'), false, _) => {
                self.split_wipe = if self.split_wipe.is_some() {
                    None
                } else {
                    self.show_before = false;
                    Some(0.5)
                };
                self.rerender_preview(false);
                HostAction::Redraw
            }
            (Key::Char('j') | Key::Char('J'), false, _) => {
                self.show_clipping = !self.show_clipping;
                self.rerender_preview(false);
                HostAction::Redraw
            }
            (Key::Char('c') | Key::Char('C'), false, false) => {
                self.active_tool = if self.active_tool == ToolCategory::Crop {
                    ToolCategory::Light
                } else {
                    ToolCategory::Crop
                };
                self.show_inspector = true;
                self.rerender_preview(false);
                HostAction::Redraw
            }
            (Key::Char('l') | Key::Char('L'), false, false) => {
                self.active_tool = ToolCategory::Lut;
                self.show_inspector = true;
                HostAction::Redraw
            }
            (Key::Char('z') | Key::Char('Z'), false, false) => {
                if let Some(ref frame) = self.preview {
                    let (_, _, cw, ch) = self.last_canvas_rect;
                    self.viewport
                        .toggle_100(cw, ch, frame.width as f32, frame.height as f32);
                }
                HostAction::Redraw
            }
            (Key::Tab, false, _) => {
                self.show_inspector = !self.show_inspector;
                HostAction::Redraw
            }
            (Key::Char('f') | Key::Char('F'), false, false) => {
                self.show_filmstrip = !self.show_filmstrip;
                HostAction::Redraw
            }
            (Key::Char('?'), false, _) | (Key::Char('/'), false, true) => {
                self.show_export_modal = false;
                self.show_shortcuts = !self.show_shortcuts;
                HostAction::Redraw
            }
            (Key::Char('m') | Key::Char('M'), false, false) => {
                self.canvas_mat = self.canvas_mat.next();
                HostAction::Redraw
            }
            (Key::Left, false, _) => {
                if self.navigate_filmstrip(-1) {
                    HostAction::Redraw
                } else {
                    HostAction::None
                }
            }
            (Key::Right, false, _) => {
                if self.navigate_filmstrip(1) {
                    HostAction::Redraw
                } else {
                    HostAction::None
                }
            }
            (Key::Char(d @ '0'..='5'), false, false) => {
                self.set_current_rating((d as u8) - b'0');
                HostAction::Redraw
            }
            (Key::Char('p') | Key::Char('P'), false, false) => {
                self.set_current_flag(1);
                HostAction::Redraw
            }
            (Key::Char('x') | Key::Char('X'), false, false) => {
                self.set_current_flag(-1);
                HostAction::Redraw
            }
            (Key::Char('u') | Key::Char('U'), false, false) => {
                self.set_current_flag(0);
                HostAction::Redraw
            }
            _ => HostAction::None,
        }
    }

    pub fn on_key_up(&mut self, key: Key) {
        if key == Key::Space {
            self.space_held = false;
        }
    }

    fn hit_test(&self, lx: f32, ly: f32) -> Option<crate::state::HitRegion> {
        // Iterate in reverse paint order so top-most modals/controls win first.
        self.hit_regions
            .iter()
            .rev()
            .find(|r| r.contains(lx, ly))
            .copied()
    }

    #[allow(clippy::too_many_arguments)]
    fn find_nearest_curve_point(
        &self,
        ch: kalab_core::curve::CurveChannel,
        gx: f32,
        gy: f32,
        gw: f32,
        gh: f32,
        lx: f32,
        ly: f32,
        max_dist: f32,
    ) -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        for (i, pt) in self.recipe.curves.points(ch).iter().enumerate() {
            let px = gx + pt.x * gw;
            let py = gy + (1.0 - pt.y) * gh;
            let dist = ((px - lx).powi(2) + (py - ly).powi(2)).sqrt();
            if dist <= max_dist && best.is_none_or(|(_, bd)| dist < bd) {
                best = Some((i, dist));
            }
        }
        best.map(|(i, _)| i)
    }

    fn reset_active_panel(&mut self) {
        let before = self.recipe.clone();
        match self.active_tool {
            ToolCategory::Light => match self.light_subtab {
                LightSubTab::Basic => self.recipe.light = LightParams::default(),
                LightSubTab::Curve => {
                    self.recipe.curves = ToneCurveParams::default();
                    self.selected_curve_pt = None;
                }
            },
            ToolCategory::Color => match self.color_subtab {
                ColorSubTab::Mix => {
                    self.recipe.color = ColorParams::default();
                    self.recipe.hsl = HslParams::default();
                }
                ColorSubTab::Grading => {
                    self.recipe.grading = ColorGradingParams::default();
                }
            },
            ToolCategory::Lut => {
                self.recipe.lut = Default::default();
                self.active_lut = None;
            }
            ToolCategory::Effects => {
                self.recipe.effects = EffectsParams::default();
            }
            ToolCategory::Crop => {
                self.recipe.geometry = GeometryParams {
                    crop: CropRect::default(),
                    ..Default::default()
                };
            }
            _ => {}
        }
        self.history.push_snapshot(before, &self.recipe);
        self.rerender_preview(false);
        self.persist_recipe_quietly();
    }
}

fn curve_inner_rect(region: crate::state::HitRegion) -> (f32, f32, f32, f32) {
    let pad = 10.0;
    (
        region.x + pad,
        region.y + pad,
        (region.w - pad * 2.0).max(16.0),
        (region.h - pad * 2.0).max(16.0),
    )
}
