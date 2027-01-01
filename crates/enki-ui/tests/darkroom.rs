//! Drives the darkroom the way a person does: painting frames, then clicking what was painted.

use std::path::{Path, PathBuf};
use std::sync::Once;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use enki_codec::recipe_io::{
    PhotoEditRecord, delete_user_preset, load_photo_record, save_photo_record, save_user_preset,
};
use enki_codec::{EncodePixels, ExportFormat, ExportOptions, SourcePixels, generate_demo_image};
use enki_core::curve::CurveChannel;
use enki_core::local::{MaskKind, MaskShape, WbPreset};
use enki_core::recipe::{AspectPreset, GradingWheelKind, NamedVersion};
use enki_core::slider::{LocalField, SliderId, ToolField};
use enki_core::storage::StoragePolicy;
use enki_core::theme::ThemeMode;
use enki_ui::ToolCategory;
use enki_ui::input::{Key, Modifiers, MouseButton};
use enki_ui::paint::Area;
use enki_ui::render::UiRenderer;
use enki_ui::state::{
    ColorSubTab, CurveMode, DarkroomState, Dialog, ExportScope, HitTarget, HostAction, LightSubTab,
    Picker, TextTarget,
};
use enki_ui::tools::TatMode;

static DIRS: AtomicUsize = AtomicUsize::new(0);

fn temp_root() -> PathBuf {
    std::env::temp_dir().join(format!("enki-ui-tests-{}", std::process::id()))
}

fn isolate() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        for name in ["XDG_DATA_HOME", "XDG_CONFIG_HOME", "APPDATA"] {
            // SAFETY: every test passes through this gate before anything reads the environment.
            unsafe { std::env::set_var(name, temp_root().join("home")) };
        }
    });
}

fn folder() -> PathBuf {
    isolate();
    let dir = temp_root().join(format!("photos-{}", DIRS.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_photo(path: &Path, w: u32, h: u32) {
    let image = generate_demo_image(w, h);
    let SourcePixels::Rgb8(rgb) = image.pixels else {
        panic!("demo is 8-bit");
    };
    let options = ExportOptions {
        format: ExportFormat::from_path(path).unwrap(),
        ..Default::default()
    };
    enki_codec::encode_image(path, w, h, EncodePixels::Rgb8(&rgb), &options, &[]).unwrap();
}

struct App {
    st: DarkroomState,
    ui: UiRenderer,
    size: (u32, u32),
    mods: Modifiers,
}

impl App {
    fn empty() -> Self {
        isolate();
        let mut app = Self {
            st: DarkroomState::new(ThemeMode::Dark),
            ui: UiRenderer::new(),
            size: (1440, 900),
            mods: Modifiers::default(),
        };
        app.frame();
        app
    }

    fn demo(w: u32, h: u32) -> Self {
        let mut app = Self::empty();
        app.st.open_demo(w, h);
        app.frame();
        app
    }

    fn opened(paths: &[PathBuf]) -> Self {
        let mut app = Self::empty();
        app.st.open_or_report(paths);
        app.frame();
        app
    }

    fn frame(&mut self) -> Vec<u8> {
        let (w, h) = self.size;
        self.ui.render_offscreen_rgba8(w, h, 1.0, &mut self.st)
    }

    fn area(&self, target: HitTarget) -> Area {
        let mut found = self.st.hit_regions.iter().rev();
        found
            .find(|r| r.target == target)
            .unwrap_or_else(|| panic!("{target:?} is not on screen"))
            .area
    }

    fn shows(&self, target: HitTarget) -> bool {
        self.st.hit_regions.iter().any(|r| r.target == target)
    }

    fn move_to(&mut self, x: f32, y: f32) {
        self.st.on_pointer_move(x, y);
        self.frame();
    }

    fn press_at(&mut self, x: f32, y: f32) -> HostAction {
        self.move_to(x, y);
        self.st.on_pointer_down(MouseButton::Left)
    }

    fn release(&mut self) {
        self.st.on_pointer_up();
        self.frame();
    }

    fn click_at(&mut self, x: f32, y: f32) -> HostAction {
        let action = self.press_at(x, y);
        self.release();
        action
    }

    /// A single click that never pairs up with an earlier one.
    fn click(&mut self, target: HitTarget) -> HostAction {
        self.st.last_click = None;
        let a = self.area(target);
        self.click_at(a.cx(), a.cy())
    }

    fn double_click(&mut self, target: HitTarget) {
        self.click(target);
        let a = self.area(target);
        self.move_to(a.cx(), a.cy());
        if let Some((at, _)) = &mut self.st.last_click {
            *at = Instant::now();
        }
        self.st.on_pointer_down(MouseButton::Left);
        self.release();
    }

    fn drag(&mut self, from: [f32; 2], to: [f32; 2]) {
        self.st.last_click = None;
        self.press_at(from[0], from[1]);
        for i in 1..=4 {
            let t = i as f32 / 4.0;
            self.move_to(
                from[0] + (to[0] - from[0]) * t,
                from[1] + (to[1] - from[1]) * t,
            );
        }
        self.release();
    }

    fn drag_slider(&mut self, id: SliderId, t: f32) {
        let a = self.area(HitTarget::Slider(id));
        let from = a.x + id.value_to_norm(self.st.slider_value(id)) * a.w;
        self.drag([from, a.cy()], [a.x + a.w * t, a.cy()]);
    }

    fn key(&mut self, key: Key) -> HostAction {
        let action = self.st.on_key_down(key, self.mods, false);
        self.st.on_key_up(key);
        self.frame();
        action
    }

    fn chord(&mut self, key: Key, ctrl: bool, shift: bool) -> HostAction {
        self.mods = Modifiers {
            ctrl,
            shift,
            alt: false,
        };
        let action = self.key(key);
        self.mods = Modifiers::default();
        self.st.set_modifiers(self.mods);
        action
    }

    fn on_image(&self, u: f32, v: f32) -> [f32; 2] {
        let a = self.st.image_area;
        [a.x + a.w * u, a.y + a.h * v]
    }

    fn toast(&self) -> &str {
        self.st.toast.as_ref().map_or("", |t| &t.message)
    }
}

fn near(a: f32, b: f32, tolerance: f32) {
    assert!(
        (a - b).abs() <= tolerance,
        "{a} is not within {tolerance} of {b}"
    );
}

#[test]
fn slider_drags_are_one_undo_step_and_reset_from_the_label() {
    let mut app = App::demo(600, 400);
    app.drag_slider(SliderId::Exposure, 0.75);
    near(app.st.recipe.light.exposure, 2.5, 0.05);
    app.drag_slider(SliderId::Contrast, 0.25);
    near(app.st.recipe.light.contrast, -50.0, 1.0);
    app.key(Key::Escape);
    app.chord(Key::Char('z'), true, false);
    assert_eq!(app.st.recipe.light.contrast, 0.0);
    app.chord(Key::Char('z'), true, false);
    assert_eq!(app.st.recipe.light.exposure, 0.0);
    app.chord(Key::Char('z'), true, true);
    near(app.st.recipe.light.exposure, 2.5, 0.05);
    app.double_click(HitTarget::SliderLabel(SliderId::Exposure));
    assert_eq!(app.st.recipe.light.exposure, 0.0);
}

#[test]
fn typed_values_are_applied_and_escape_discards_them() {
    let mut app = App::demo(600, 400);
    let value = HitTarget::SliderValue(SliderId::Exposure);
    app.click(value);
    app.st.on_text("-1,25x");
    app.key(Key::Enter);
    near(app.st.recipe.light.exposure, -1.25, 1e-4);
    app.click(value);
    app.st.on_text("4");
    app.key(Key::Escape);
    near(app.st.recipe.light.exposure, -1.25, 1e-4);
    app.click(value);
    app.st.on_text("99");
    app.click(HitTarget::ToolRail(ToolCategory::Effects));
    assert_eq!(app.st.recipe.light.exposure, 5.0);
}

#[test]
fn typing_in_a_field_never_triggers_shortcuts() {
    let mut app = App::demo(600, 400);
    app.click(HitTarget::TopExport);
    app.click(HitTarget::EditText(TextTarget::ExportTemplate));
    for c in ['c', 'x', '5'] {
        app.key(Key::Char(c));
        app.st.on_text(&c.to_string());
    }
    assert_eq!(app.st.active_tool, ToolCategory::Light);
    assert_eq!((app.st.rating, app.st.flag), (0, 0));
    app.key(Key::Enter);
    assert!(app.st.export_options.name_template.ends_with("cx5"));
}

#[test]
fn escape_during_a_drag_restores_the_starting_value() {
    let mut app = App::demo(600, 400);
    let a = app.area(HitTarget::Slider(SliderId::Exposure));
    app.press_at(a.cx(), a.cy());
    app.move_to(a.right(), a.cy());
    assert!(app.st.recipe.light.exposure > 4.0);
    app.key(Key::Escape);
    app.release();
    assert_eq!(app.st.recipe.light.exposure, 0.0);
    assert!(!app.st.history.can_undo());
}

#[test]
fn undo_during_a_drag_finishes_the_drag_first() {
    let mut app = App::demo(600, 400);
    let a = app.area(HitTarget::Slider(SliderId::Exposure));
    app.press_at(a.cx(), a.cy());
    app.move_to(a.right(), a.cy());
    app.chord(Key::Char('z'), true, false);
    app.move_to(a.x, a.cy());
    app.release();
    assert_eq!(app.st.recipe.light.exposure, 0.0);
    assert!(app.st.history.can_redo());
}

#[test]
fn wheel_nudges_merge_into_one_undo_step_and_survive_leaving_the_photo() {
    let mut app = App::demo(600, 400);
    let a = app.area(HitTarget::Slider(SliderId::Contrast));
    app.move_to(a.cx(), a.cy());
    for _ in 0..3 {
        app.st.on_scroll(0.0, -1.0);
    }
    assert_eq!(app.st.recipe.light.contrast, 3.0);
    let due = app.st.next_deadline().unwrap();
    assert!(app.st.tick(due + Duration::from_secs(1)));
    app.chord(Key::Char('z'), true, false);
    assert_eq!(app.st.recipe.light.contrast, 0.0);

    let dir = folder();
    let paths = ["a.jpg", "b.jpg"].map(|n| dir.join(n));
    write_photo(&paths[0], 300, 200);
    write_photo(&paths[1], 320, 200);
    let mut app = App::opened(&paths[..1]);
    let a = app.area(HitTarget::Slider(SliderId::Contrast));
    app.move_to(a.cx(), a.cy());
    app.st.on_scroll(0.0, -2.0);
    app.key(Key::Right);
    assert_eq!(app.st.display_name, "b.jpg");
    assert_eq!(app.st.recipe.light.contrast, 0.0);
    app.key(Key::Left);
    assert_eq!(app.st.recipe.light.contrast, 2.0);
}

#[test]
fn zoom_shows_native_pixels_and_pans_with_space() {
    let mut app = App::demo(4000, 2600);
    assert!(app.st.viewport.fit && app.st.detail.is_none());
    let p = app.on_image(0.25, 0.25);
    app.move_to(p[0], p[1]);
    app.key(Key::Char('z'));
    near(app.st.image_area.w, 4000.0, 1.0);
    let under = app.st.uv_at(p);
    near(under[0], 0.25, 0.01);
    near(under[1], 0.25, 0.01);
    assert_eq!(app.st.detail.as_ref().unwrap().view.full, [4000, 2600]);

    let before = app.st.image_area.x;
    app.st.on_key_down(Key::Space, Modifiers::default(), false);
    app.press_at(p[0], p[1]);
    app.move_to(p[0] - 60.0, p[1]);
    app.release();
    app.st.on_key_up(Key::Space);
    near(app.st.image_area.x, before - 60.0, 0.5);
    app.key(Key::Char('z'));
    assert!(app.st.viewport.fit);
    let fit = app.st.image_area.w;
    app.st.on_scroll(0.0, -1.0);
    app.frame();
    assert!(app.st.image_area.w > fit);
}

#[test]
fn toasts_disappear_on_their_own() {
    let mut app = App::demo(600, 400);
    app.key(Key::Char('3'));
    assert!(app.toast().contains('3'));
    let due = app.st.next_deadline().unwrap();
    assert!(app.st.tick(due + Duration::from_secs(10)));
    assert!(app.st.toast.is_none());
    assert!(
        app.st.next_deadline().is_none(),
        "an idle window must sleep"
    );
}

#[test]
fn ratings_flags_and_edits_are_saved_and_come_back() {
    let dir = folder();
    let path = dir.join("rated.png");
    write_photo(&path, 300, 200);
    let mut app = App::opened(std::slice::from_ref(&path));
    app.key(Key::Char('4'));
    app.key(Key::Char('p'));
    app.drag_slider(SliderId::Exposure, 0.6);
    let exposure = app.st.recipe.light.exposure;
    let due = app.st.save_due.unwrap();
    app.st.tick(due + Duration::from_secs(1));
    let record = load_photo_record(&path).unwrap();
    assert_eq!((record.rating, record.flag), (4, 1));
    assert_eq!(record.recipe.light.exposure, exposure);

    let mut again = App::opened(std::slice::from_ref(&path));
    assert_eq!((again.st.rating, again.st.flag), (4, 1));
    again.key(Key::Char('0'));
    again.key(Key::Char('u'));
    assert_eq!((again.st.rating, again.st.flag), (0, 0));
    assert_eq!(again.st.request_quit(), HostAction::Quit);
    assert_eq!(load_photo_record(&path).unwrap().rating, 0);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
}

#[test]
fn stepping_back_reopens_the_same_pixels_from_memory() {
    let dir = folder();
    for (name, w) in [("a.png", 360), ("b.png", 320)] {
        write_photo(&dir.join(name), w, 240);
    }
    let mut app = App::opened(&[dir.join("a.png")]);
    app.drag_slider(SliderId::Exposure, 0.6);
    let before = app.st.preview.as_ref().unwrap().rgba.clone();
    app.key(Key::Right);
    assert_eq!(app.st.working.as_ref().unwrap().width(), 320);
    assert_eq!(app.st.recent.len(), 1);
    app.key(Key::Left);
    assert_eq!(app.st.working.as_ref().unwrap().width(), 360);
    assert_eq!(app.st.preview.as_ref().unwrap().rgba, before);
    assert_eq!(app.st.metadata.width, 360);
}

#[test]
fn sidecar_switch_writes_next_to_the_photo() {
    let dir = folder();
    let path = dir.join("side.png");
    write_photo(&path, 300, 200);
    let mut app = App::opened(std::slice::from_ref(&path));
    app.drag_slider(SliderId::Exposure, 0.6);
    app.click(HitTarget::ToolRail(ToolCategory::Versions));
    app.click(HitTarget::SidecarToggle);
    let sidecar = dir.join("side.png.enki.json");
    assert!(sidecar.is_file());
    let mut app = App::opened(std::slice::from_ref(&path));
    assert!(app.st.recipe.light.exposure > 0.5);
    app.click(HitTarget::ToolRail(ToolCategory::Versions));
}

#[test]
fn crop_drags_handles_and_escape_puts_the_old_crop_back() {
    let mut app = App::demo(900, 600);
    app.key(Key::Char('c'));
    let (from, to) = (app.on_image(1.0, 1.0), app.on_image(0.5, 0.75));
    app.drag(from, to);
    let c = app.st.recipe.geometry.crop;
    near(c.w, 0.5, 0.01);
    near(c.h, 0.75, 0.01);
    assert_eq!(app.st.recipe.geometry.aspect_preset, AspectPreset::Free);
    let (from, to) = (app.on_image(0.25, 0.3), app.on_image(0.45, 0.4));
    app.drag(from, to);
    near(app.st.recipe.geometry.crop.x, 0.2, 0.01);
    app.key(Key::Enter);
    assert_eq!(app.st.active_tool, ToolCategory::Light);
    near(app.st.view_dims().unwrap().0 as f32, 450.0, 8.0);

    app.key(Key::Char('c'));
    app.click(HitTarget::AspectPreset(AspectPreset::Square1x1));
    let g = app.st.recipe.geometry.crop;
    near(g.w * 900.0, g.h * 600.0, 1.0);
    let corner = [g.x + g.w, g.y + g.h];
    let from = app.on_image(corner[0], corner[1]);
    app.drag(from, [from[0] - 120.0, from[1] - 40.0]);
    let g = app.st.recipe.geometry.crop;
    near(g.w * 900.0, g.h * 600.0, 1.5);
    app.key(Key::Escape);
    near(app.st.recipe.geometry.crop.w, 0.5, 0.01);
}

#[test]
fn rotating_keeps_the_cropped_content() {
    let mut app = App::demo(900, 600);
    app.key(Key::Char('c'));
    let (from, to) = (app.on_image(1.0, 1.0), app.on_image(0.5, 0.5));
    app.drag(from, to);
    app.click(HitTarget::RotateCw);
    let c = app.st.recipe.geometry.crop;
    near(c.x, 0.5, 0.01);
    near(c.y, 0.0, 0.01);
    app.click(HitTarget::FlipH);
    near(app.st.recipe.geometry.crop.x, 0.0, 0.01);
    app.click(HitTarget::ResetCrop);
    assert!(app.st.recipe.geometry == Default::default());
}

#[test]
fn dragging_outside_the_crop_straightens() {
    let mut app = App::demo(900, 600);
    app.key(Key::Char('c'));
    let (from, to) = (app.on_image(1.0, 1.0), app.on_image(0.6, 0.6));
    app.drag(from, to);
    let from = app.on_image(0.9, 0.3);
    app.drag(from, [from[0], from[1] + 40.0]);
    let deg = app.st.recipe.geometry.straighten_deg;
    assert!((1.0..20.0).contains(&deg), "{deg}");
}

#[test]
fn masks_are_drawn_adjusted_and_deleted() {
    let mut app = App::demo(900, 600);
    app.key(Key::Char('m'));
    app.click(HitTarget::MaskAdd(MaskKind::Linear));
    let (from, to) = (app.on_image(0.5, 0.2), app.on_image(0.5, 0.6));
    app.drag(from, to);
    let Some(MaskShape::Linear { from, to }) = app.st.active_shape().cloned() else {
        panic!("a linear gradient is selected");
    };
    assert!(to[1] - from[1] > 0.1);
    let exposure = SliderId::Local(0, LocalField::Exposure);
    app.drag_slider(exposure, 0.2);
    assert!(app.st.slider_value(exposure) < -1.0);
    app.click(HitTarget::MaskComponentAdd(MaskKind::Brush));
    let (from, to) = (app.on_image(0.2, 0.2), app.on_image(0.6, 0.2));
    app.drag(from, to);
    let Some(MaskShape::Brush { strokes }) = app.st.active_shape() else {
        panic!("the brush is selected");
    };
    assert!(strokes.len() == 1 && strokes[0].points.len() > 2);
    app.chord(Key::Char('z'), true, false);
    assert!(
        matches!(app.st.active_shape(), Some(MaskShape::Brush { strokes }) if strokes.is_empty())
    );
    app.click(HitTarget::MaskAdd(MaskKind::Radial));
    assert_eq!(app.st.recipe.masks.len(), 2);
    app.click(HitTarget::MaskDuplicate(1));
    assert_eq!(app.st.recipe.masks.len(), 3);
    app.key(Key::Delete);
    app.key(Key::Delete);
    app.key(Key::Delete);
    assert!(app.st.recipe.masks.is_empty());
}

#[test]
fn clicks_queued_behind_a_delete_are_harmless() {
    let mut app = App::demo(600, 400);
    app.key(Key::Char('m'));
    app.click(HitTarget::MaskAdd(MaskKind::Luma));
    let a = app.area(HitTarget::MaskDelete(0));
    app.move_to(a.cx(), a.cy());
    for _ in 0..3 {
        app.st.on_pointer_down(MouseButton::Left);
        app.st.on_pointer_up();
    }
    assert!(app.st.recipe.masks.is_empty());
}

#[test]
fn healing_paints_moves_and_deletes_spots() {
    let mut app = App::demo(900, 600);
    app.key(Key::Char('h'));
    let p = app.on_image(0.3, 0.3);
    app.click_at(p[0], p[1]);
    assert_eq!(app.st.recipe.heals.len(), 1);
    let start = app.st.recipe.heals[0].points[0];
    app.drag(p, [p[0] + 80.0, p[1]]);
    assert_eq!(app.st.recipe.heals.len(), 1);
    assert!(app.st.recipe.heals[0].points[0][0] > start[0] + 0.02);
    let (from, to) = (app.on_image(0.6, 0.7), app.on_image(0.8, 0.7));
    app.drag(from, to);
    assert_eq!(app.st.recipe.heals.len(), 2);
    assert!(app.st.recipe.heals[1].points.len() > 2);
    app.key(Key::Delete);
    assert_eq!(app.st.recipe.heals.len(), 1);
    let size = app.st.tool(ToolField::HealSize);
    app.key(Key::Char(']'));
    assert!(app.st.tool(ToolField::HealSize) > size);
}

#[test]
fn curve_points_are_added_dragged_and_removed() {
    let mut app = App::demo(600, 400);
    app.click(HitTarget::LightSubTab(LightSubTab::Curve));
    app.click(HitTarget::CurveMode(CurveMode::Point(CurveChannel::Red)));
    let g = app.area(HitTarget::CurveCanvas);
    app.drag([g.cx(), g.cy()], [g.cx(), g.y + g.h * 0.3]);
    let pts = app.st.recipe.curves.points(CurveChannel::Red).to_vec();
    assert_eq!(pts.len(), 3);
    assert!(pts[1].y > 0.65);
    app.key(Key::Delete);
    assert_eq!(app.st.recipe.curves.points(CurveChannel::Red).len(), 2);
    app.drag([g.cx(), g.cy()], [g.cx() - 20.0, g.bottom() + 90.0]);
    assert_eq!(app.st.recipe.curves.points(CurveChannel::Red).len(), 2);
    app.click(HitTarget::CurveMode(CurveMode::Parametric));
    let s = app.area(HitTarget::CurveSplit(1));
    app.drag([s.cx(), s.cy()], [s.cx() + 26.0, s.cy()]);
    near(app.st.recipe.curves.parametric.splits[1], 0.6, 0.01);
}

#[test]
fn eyedroppers_and_wheels_change_color() {
    let mut app = App::demo(900, 600);
    app.key(Key::Char('w'));
    assert_eq!(app.st.picker, Some(Picker::WhiteBalance));
    let p = app.on_image(0.3, 0.1);
    app.click_at(p[0], p[1]);
    assert!(app.st.recipe.color.temp > 10.0, "a blue sample warms up");
    assert!(app.st.picker.is_none());
    app.click(HitTarget::WbPreset(WbPreset::AsShot));
    assert_eq!(app.st.recipe.color.temp, 0.0);

    app.click(HitTarget::Tat(TatMode::Sat));
    app.drag(p, [p[0], p[1] - 80.0]);
    let blue = app.st.recipe.hsl.bands.iter().map(|b| b.saturation);
    assert!(blue.fold(0.0, f32::max) > 30.0);
    app.key(Key::Escape);
    assert!(app.st.tat.is_none());

    app.click(HitTarget::ColorSubTab(ColorSubTab::Point));
    app.click(HitTarget::Pick(Picker::PointColor));
    app.click_at(p[0], p[1]);
    assert_eq!(app.st.recipe.point_colors.len(), 1);
    app.click(HitTarget::PointDelete(0));
    assert!(app.st.recipe.point_colors.is_empty());

    app.click(HitTarget::ColorSubTab(ColorSubTab::Grading));
    let w = app.area(HitTarget::GradingWheel(GradingWheelKind::Shadows));
    app.drag([w.cx(), w.cy()], [w.cx() + w.w * 0.25, w.cy()]);
    near(
        app.st.recipe.grading.wheel(GradingWheelKind::Shadows).sat,
        50.0,
        3.0,
    );
    app.double_click(HitTarget::GradingWheel(GradingWheelKind::Shadows));
    assert_eq!(
        app.st.recipe.grading.wheel(GradingWheelKind::Shadows).sat,
        0.0
    );
}

#[test]
fn hovering_a_preset_previews_it_without_editing() {
    let mut app = App::demo(600, 400);
    app.click(HitTarget::ToolRail(ToolCategory::Presets));
    let plain = app.st.preview.as_ref().unwrap().rgba.clone();
    let a = app.area(HitTarget::ApplyBuiltinPreset(4));
    app.move_to(a.cx(), a.cy());
    assert_ne!(app.st.preview.as_ref().unwrap().rgba, plain);
    assert!(app.st.recipe.is_identity());
    app.st.on_pointer_leave();
    app.frame();
    assert_eq!(app.st.preview.as_ref().unwrap().rgba, plain);
    app.click(HitTarget::ApplyBuiltinPreset(4));
    assert!(!app.st.recipe.is_identity());
}

#[test]
fn saved_presets_never_replace_each_other() {
    let mut app = App::demo(600, 400);
    app.drag_slider(SliderId::Exposure, 0.6);
    app.click(HitTarget::ToolRail(ToolCategory::Presets));
    let first = app.st.user_presets.len();
    app.st.save_current_as_user_preset();
    app.st.save_current_as_user_preset();
    let ids: Vec<_> = app.st.user_presets[first..].iter().map(|p| &p.id).collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
    app.st.rename_user_preset(first, "Harbour Light");
    let stored = DarkroomState::new(ThemeMode::Dark).user_presets;
    assert!(stored.iter().any(|p| p.name == "Harbour Light"));
    app.st.delete_user_preset_at(first);
    let stored = DarkroomState::new(ThemeMode::Dark).user_presets;
    assert!(!stored.iter().any(|p| p.name == "Harbour Light"));
}

#[test]
fn before_view_is_held_or_toggled_and_split_can_be_dragged() {
    let mut app = App::demo(600, 400);
    app.key(Key::Char('\\'));
    assert!(app.st.show_before, "a tap toggles");
    app.key(Key::Char('\\'));
    assert!(!app.st.show_before);
    app.st
        .on_key_down(Key::Char('\\'), Modifiers::default(), false);
    app.st
        .on_key_down(Key::Char('\\'), Modifiers::default(), true);
    app.st.before_pressed = Some(Instant::now() - Duration::from_secs(1));
    app.st.on_key_up(Key::Char('\\'));
    assert!(!app.st.show_before, "letting go of a hold ends it");

    app.key(Key::Char('y'));
    let d = app.area(HitTarget::SplitDivider);
    let to = app.on_image(0.2, 0.5);
    app.drag([d.cx(), d.cy()], to);
    near(app.st.split_wipe.unwrap(), 0.2, 0.01);
    app.key(Key::Escape);
    assert!(app.st.split_wipe.is_none());
}

#[test]
fn modal_windows_block_everything_underneath() {
    let mut app = App::demo(600, 400);
    let slider = app.area(HitTarget::Slider(SliderId::Exposure));
    app.click(HitTarget::TopExport);
    assert!(app.st.show_export_modal);
    app.key(Key::Char('c'));
    assert_eq!(app.st.active_tool, ToolCategory::Light);
    app.click_at(slider.right() - 5.0, slider.cy());
    assert_eq!(app.st.recipe.light.exposure, 0.0);
    assert!(
        !app.st.show_export_modal,
        "clicking beside a modal closes it"
    );
    app.key(Key::Char('?'));
    assert!(app.st.show_shortcuts);
    app.key(Key::Escape);
    assert!(!app.st.show_shortcuts);
}

#[test]
fn photos_never_get_overwritten_by_exports() {
    let dir = folder();
    let path = dir.join("keep.jpg");
    write_photo(&path, 300, 200);
    let bytes = std::fs::read(&path).unwrap();
    let mut app = App::opened(std::slice::from_ref(&path));
    app.click(HitTarget::TopExport);
    let action = app.click(HitTarget::ExportConfirm);
    assert_eq!(action, HostAction::Dialog(Dialog::SaveExport));
    let spec = app.st.dialog_spec(Dialog::SaveExport);
    assert_eq!(spec.start.file_name().unwrap(), "keep-enki.jpg");
    app.st.dialog_result(Dialog::SaveExport, path.clone());
    assert!(app.toast().contains("never overwrites"));
    app.st.dialog_result(Dialog::SaveExport, spec.start.clone());
    assert!(spec.start.is_file(), "{}", app.toast());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

#[test]
fn batch_export_reports_broken_photos_and_keeps_old_results() {
    let dir = folder();
    for n in ["a.jpg", "b.jpg"] {
        write_photo(&dir.join(n), 300, 200);
    }
    std::fs::write(dir.join("broken.jpg"), b"not a photo").unwrap();
    let out = folder();
    let mut app = App::opened(&[dir.join("a.jpg")]);
    assert_eq!(app.st.filmstrip.len(), 3);
    app.st.export_scope = ExportScope::AllInFolder;
    app.st.batch_export_to(&out).unwrap();
    assert!(app.toast().contains("Exported 2 of 3"), "{}", app.toast());
    app.st.batch_export_to(&out).unwrap();
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 4);
    assert!(app.st.export_run.is_none());

    let item = app.area(HitTarget::FilmstripItem(1));
    app.st.last_click = None;
    app.st.set_modifiers(Modifiers {
        ctrl: true,
        ..Default::default()
    });
    app.click_at(item.cx(), item.cy());
    assert_eq!(app.st.export_scope, ExportScope::Selected);
    assert_eq!(app.st.selected_count(), 2);
}

#[test]
fn a_half_downloaded_photo_warns_and_fails_batch_export() {
    let dir = folder();
    for n in ["a.jpg", "b.jpg", "c.jpg"] {
        write_photo(&dir.join(n), 300, 200);
    }
    for n in ["a.jpg", "b.jpg"] {
        let whole = std::fs::read(dir.join(n)).unwrap();
        std::fs::write(dir.join(n), &whole[..whole.len() / 2]).unwrap();
    }
    let out = folder();
    let mut app = App::opened(&[dir.join("a.jpg")]);
    assert!(app.st.working.is_some());
    assert!(app.toast().contains("incomplete"), "{}", app.toast());
    app.st.export_scope = ExportScope::AllInFolder;
    app.st.batch_export_to(&out).unwrap();
    assert!(app.toast().contains("Exported 1 of 3"), "{}", app.toast());
    assert!(app.toast().contains("incomplete"), "{}", app.toast());
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 1);

    app.st.export_current_to(&out.join("rescued.jpg")).unwrap();
    assert!(out.join("rescued.jpg").exists());
}

#[test]
fn a_broken_photo_shows_an_error_and_the_next_one_still_opens() {
    let dir = folder();
    std::fs::write(dir.join("a.jpg"), b"nope").unwrap();
    write_photo(&dir.join("b.jpg"), 300, 200);
    let mut app = App::opened(&[dir.join("a.jpg")]);
    assert!(app.st.error_message.is_some() && app.st.working.is_none());
    app.key(Key::Right);
    assert!(app.st.error_message.is_none() && app.st.working.is_some());
    app.st.open_or_report(&[dir.join("missing.jpg")]);
    assert!(app.toast().contains("does not exist"));
    assert_eq!(app.st.display_name, "b.jpg");
}

#[test]
fn filmstrip_scrolls_to_its_last_photo() {
    let mut app = App::demo(600, 400);
    app.st.populate_demo_filmstrip();
    for _ in 0..3 {
        let copy = app.st.filmstrip.clone();
        app.st.filmstrip.extend(copy);
    }
    app.frame();
    let a = app.area(HitTarget::FilmstripArea);
    app.move_to(a.cx(), a.cy());
    for _ in 0..80 {
        app.st.on_scroll(0.0, 1.0);
    }
    app.frame();
    let last = app.area(HitTarget::FilmstripItem(app.st.filmstrip.len() - 1));
    assert!(last.right() <= a.right() && last.right() > a.right() - 30.0);
}

#[test]
fn xmp_round_trips_through_the_dialogs() {
    let dir = folder();
    let mut app = App::demo(600, 400);
    app.drag_slider(SliderId::Exposure, 0.7);
    app.drag_slider(SliderId::Highlights, 0.2);
    let (exposure, highlights) = (app.st.recipe.light.exposure, app.st.recipe.light.highlights);
    app.st.dialog_result(Dialog::SaveXmp, dir.join("look"));
    app.st.restore_original_version();
    app.st.accept_dropped(&[dir.join("look.xmp")]);
    near(app.st.recipe.light.exposure, exposure, 0.01);
    near(app.st.recipe.light.highlights, highlights, 1.0);
}

#[test]
fn luts_load_bake_and_report_missing_files() {
    let dir = folder();
    let mut app = App::demo(600, 400);
    app.key(Key::Char('l'));
    assert!(!app.shows(HitTarget::Slider(SliderId::Exposure)));
    app.st.set_slider(SliderId::Contrast, 40.0);
    app.st.dialog_result(Dialog::SaveLut, dir.join("look.cube"));
    app.st.restore_original_version();
    app.st.dialog_result(Dialog::LoadLut, dir.join("look.cube"));
    assert!(app.st.active_lut.is_some());
    app.chord(Key::Char('z'), true, false);
    assert!(app.st.active_lut.is_none());
    std::fs::remove_file(dir.join("look.cube")).unwrap();
    app.chord(Key::Char('z'), true, true);
    assert!(app.toast().contains("LUT file missing"));
}

#[test]
fn every_panel_paints_at_every_size_with_its_controls_clickable() {
    let mut app = App::demo(900, 600);
    app.st.populate_demo_filmstrip();
    for size in [(1, 1), (320, 200), (640, 400), (900, 560), (2560, 1440)] {
        app.size = size;
        for tool in ToolCategory::ALL {
            app.st.enter_tool(tool);
            app.frame();
            for r in &app.st.hit_regions {
                assert!(r.area.w > 0.0 && r.area.h > 0.0, "{tool:?} {size:?} {r:?}");
            }
        }
    }
}

#[test]
fn closing_waits_for_nothing_but_saves_everything() {
    let mut app = App::empty();
    assert_eq!(app.key(Key::Escape), HostAction::Quit);
    let a = app.st.canvas_area;
    let action = app.click_at(a.cx(), a.cy());
    assert_eq!(action, HostAction::Dialog(Dialog::OpenImage));
    app.key(Key::Char('5'));
    assert_eq!(app.st.rating, 0);
}

/// Random clicks, drags, wheels, and keys must never panic or leave the recipe out of bounds.
fn random_input(seed: u32) {
    let dir = folder();
    for n in ["a.jpg", "b.png", "c.jpg"] {
        write_photo(&dir.join(n), 240, 160);
    }
    let mut seed = seed;
    let mut next = move |n: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed % n
    };
    let keys = [
        Key::Escape,
        Key::Enter,
        Key::Tab,
        Key::Space,
        Key::Left,
        Key::Right,
        Key::Up,
        Key::Down,
        Key::Delete,
        Key::Backspace,
    ];
    let chars = "abcdefghijklmnopqrstuvwxyz0123456789+-=[]{}?\\";
    let mut app = App::opened(&[dir.join("a.jpg")]);
    app.size = (1000, 640);
    for step in 0..1500 {
        let mods = Modifiers {
            ctrl: next(6) == 0,
            shift: next(5) == 0,
            alt: next(9) == 0,
        };
        app.st.set_modifiers(mods);
        match next(10) {
            0..=2 => {
                app.st.on_pointer_move(next(1000) as f32, next(640) as f32);
            }
            3..=4 if !app.st.hit_regions.is_empty() => {
                let i = next(app.st.hit_regions.len() as u32) as usize;
                let a = app.st.hit_regions[i].area;
                app.st.on_pointer_move(a.cx(), a.cy());
                let button = [MouseButton::Left, MouseButton::Left, MouseButton::Right];
                app.st.on_pointer_down(button[next(3) as usize]);
            }
            5 => {
                app.st.on_pointer_up();
            }
            6 => {
                app.st.on_scroll(next(3) as f32 - 1.0, next(5) as f32 - 2.0);
            }
            7 => {
                let key = keys[next(keys.len() as u32) as usize];
                app.st.on_key_down(key, mods, next(4) == 0);
                app.st.on_key_up(key);
            }
            8 => {
                let c = chars.as_bytes()[next(chars.len() as u32) as usize] as char;
                app.st.on_key_down(Key::Char(c), mods, false);
                app.st.on_text(&c.to_string());
            }
            _ => {
                app.st.tick(Instant::now() + Duration::from_millis(700));
            }
        }
        if next(3) == 0 {
            app.frame();
        }
        if step % 50 == 0 {
            app.st.finish_drag();
            let mut clamped = app.st.recipe.clone();
            clamped.clamp_in_place();
            assert!(clamped == app.st.recipe, "out of bounds at step {step}");
        }
    }
}

macro_rules! random_input {
    ($($name:ident $seed:literal)+) => {$(
        #[test]
        fn $name() {
            random_input($seed);
        }
    )+};
}

random_input! {
    random_input_a 0x9E37_79B9
    random_input_b 0x1234_5677
    random_input_c 0x0BAD_CAFE
    random_input_d 0x7F4A_7C15
}

fn edit_elsewhere(path: &Path, change: impl FnOnce(&mut PhotoEditRecord)) {
    let mut record = load_photo_record(path).unwrap_or_default();
    change(&mut record);
    std::thread::sleep(Duration::from_millis(20));
    save_photo_record(path, &record, StoragePolicy::UserStore).unwrap();
}

#[test]
fn edits_saved_by_another_process_appear_and_can_be_undone() {
    let path = folder().join("shared.png");
    write_photo(&path, 320, 210);
    let mut app = App::opened(std::slice::from_ref(&path));
    app.drag_slider(SliderId::Exposure, 0.6);
    let mine = app.st.recipe.clone();
    app.st.tick(Instant::now() + Duration::from_secs(1));
    assert!(!app.st.sync_from_disk());

    edit_elsewhere(&path, |r| r.recipe.light.contrast = 40.0);
    assert!(app.st.sync_from_disk());
    assert_eq!(app.st.recipe.light.contrast, 40.0);
    assert!(app.st.save_due.is_none());
    assert!(!app.st.sync_from_disk());
    app.st.undo();
    assert_eq!(app.st.recipe, mine);
}

#[test]
fn unsaved_edits_win_over_another_process_but_its_versions_are_kept() {
    let path = folder().join("busy.png");
    write_photo(&path, 330, 210);
    let mut app = App::opened(std::slice::from_ref(&path));
    app.drag_slider(SliderId::Exposure, 0.6);
    let mine = app.st.recipe.clone();
    edit_elsewhere(&path, |r| {
        r.recipe.light.contrast = 40.0;
        r.versions.push(NamedVersion {
            name: "Agent edit".to_string(),
            created_unix: 1,
            recipe: r.recipe.clone(),
        });
    });
    app.st.tick(Instant::now() + Duration::from_secs(1));
    let saved = load_photo_record(&path).unwrap();
    assert_eq!(saved.recipe, mine);
    assert_eq!(saved.versions[0].recipe.light.contrast, 40.0);
}

#[test]
fn presets_saved_by_another_process_appear() {
    let mut app = App::demo(300, 200);
    let mut preset = app.st.builtin_presets[0].clone();
    (preset.id, preset.name) = ("from-outside".into(), "From outside".into());
    save_user_preset(&preset).unwrap();
    assert!(app.st.sync_from_disk());
    assert!(app.st.user_presets.iter().any(|p| p.name == "From outside"));
    delete_user_preset("from-outside").unwrap();
}
