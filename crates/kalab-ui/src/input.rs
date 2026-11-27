//! Platform-agnostic pointer & keyboard controller for `DarkroomState`.

use std::time::{Duration, Instant};

use kalab_core::recipe::{ColorParams, CropRect, GeometryParams, HslParams, LightParams};

use crate::ToolCategory;
use crate::state::{ActiveDrag, DarkroomState, HitTarget, HostAction};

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
                    self.rerender_preview(false);
                    self.persist_recipe_quietly();
                }
                HostAction::Redraw
            }
            HitTarget::TopRedo => {
                if self.history.redo(&mut self.recipe) {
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
            HitTarget::FilmstripItem(idx) => {
                if let Some(item) = self.filmstrip.get(idx) {
                    let path = item.path.clone();
                    let _ = self.open_path(&path);
                }
                HostAction::Redraw
            }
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
            HitTarget::ExportConfirm => HostAction::ExportSaveDialog,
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
            if matches!(drag, ActiveDrag::Slider { .. }) {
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
            (Key::Char('e') | Key::Char('E'), true, true) => {
                self.show_shortcuts = false;
                self.show_export_modal = !self.show_export_modal;
                HostAction::Redraw
            }
            (Key::Char('z') | Key::Char('Z'), true, false) => {
                if self.history.undo(&mut self.recipe) {
                    self.rerender_preview(false);
                    self.persist_recipe_quietly();
                }
                HostAction::Redraw
            }
            (Key::Char('z') | Key::Char('Z'), true, true) | (Key::Char('y'), true, false) => {
                if self.history.redo(&mut self.recipe) {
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
                if let Some(idx) = self.filmstrip_index
                    && let Some(item) = self.filmstrip.get_mut(idx)
                {
                    item.rating = (d as u8) - b'0';
                    return HostAction::Redraw;
                }
                HostAction::None
            }
            (Key::Char('p') | Key::Char('P'), false, false) => {
                if let Some(idx) = self.filmstrip_index
                    && let Some(item) = self.filmstrip.get_mut(idx)
                {
                    item.flag = 1;
                    return HostAction::Redraw;
                }
                HostAction::None
            }
            (Key::Char('x') | Key::Char('X'), false, false) => {
                if let Some(idx) = self.filmstrip_index
                    && let Some(item) = self.filmstrip.get_mut(idx)
                {
                    item.flag = -1;
                    return HostAction::Redraw;
                }
                HostAction::None
            }
            (Key::Char('u') | Key::Char('U'), false, false) => {
                if let Some(idx) = self.filmstrip_index
                    && let Some(item) = self.filmstrip.get_mut(idx)
                {
                    item.flag = 0;
                    return HostAction::Redraw;
                }
                HostAction::None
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

    fn reset_active_panel(&mut self) {
        let before = self.recipe.clone();
        match self.active_tool {
            ToolCategory::Light => self.recipe.light = LightParams::default(),
            ToolCategory::Color => {
                self.recipe.color = ColorParams::default();
                self.recipe.hsl = HslParams::default();
            }
            ToolCategory::Lut => {
                self.recipe.lut = Default::default();
                self.active_lut = None;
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
