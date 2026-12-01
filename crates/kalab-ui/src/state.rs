//! Platform-agnostic interactive darkroom state, Auto Tone solver, M2 workflow state
//! (Tone Curves, 3-Way Color Grading, Effects, Presets, Copy/Paste, Named Versions,
//! Filmstrip Thumbnails & Ratings/Flags, Batch Export), and hit-tested UI actions.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use kalab_codec::recipe_io::{
    PhotoEditRecord, delete_user_preset, list_user_presets, load_cube_lut, load_photo_record,
    save_photo_record, save_user_preset,
};
use kalab_codec::{
    DecodedImage, ExportFormat, ExportOptions, ImageMetadata, SourcePixels, decode_image,
    decode_thumbnail, downsample_rgba8_thumb, encode_image, generate_demo_image,
    list_sibling_images,
};
use kalab_core::curve::{CurveChannel, CurvePoint, default_curve_points};
use kalab_core::history::UndoStack;
use kalab_core::lut::{BuiltinLut, Lut3D};
use kalab_core::preset::{Preset, builtin_presets, slugify_preset_name};
use kalab_core::recipe::{
    AspectPreset, CopyMask, CropRect, EditRecipe, GradingWheelKind, HslChannel, LutPlacement,
    NamedVersion,
};
use kalab_core::slider::SliderId;
use kalab_core::storage::StoragePolicy;
use kalab_core::theme::ThemeMode;
use kalab_core::viewport::Viewport;
use kalab_engine::{
    RenderFlags, RenderedFrame, WorkingImage, bake_cube_lut, render_export, render_preview,
};

use crate::ToolCategory;

/// Canvas background mat color mode (useful when color-grading in light OS theme).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CanvasMat {
    #[default]
    Theme,
    Gray18,
    Black,
}

impl CanvasMat {
    pub fn next(self) -> Self {
        match self {
            Self::Theme => Self::Gray18,
            Self::Gray18 => Self::Black,
            Self::Black => Self::Theme,
        }
    }
}

/// Sub-tab inside the Light inspector panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LightSubTab {
    #[default]
    Basic,
    Curve,
}

/// Active mode inside the Tone Curve widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurveMode {
    Parametric,
    Point(CurveChannel),
}

impl Default for CurveMode {
    fn default() -> Self {
        Self::Point(CurveChannel::Master)
    }
}

/// Quick one-click curve shapes in the Point Curve editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurvePreset {
    Linear,
    MediumContrast,
    StrongContrast,
    FadedFilm,
}

impl CurvePreset {
    pub const ALL: [Self; 4] = [
        Self::Linear,
        Self::MediumContrast,
        Self::StrongContrast,
        Self::FadedFilm,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::MediumContrast => "Medium S",
            Self::StrongContrast => "Strong S",
            Self::FadedFilm => "Faded Film",
        }
    }
}

/// Sub-tab inside the Color inspector panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorSubTab {
    #[default]
    Mix,
    Grading,
}

/// View layout inside the 3-Way + Global Color Grading sub-tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GradingViewMode {
    #[default]
    ThreeWay,
    Single(GradingWheelKind),
}

/// Individual category toggles for selective Copy/Paste Settings and Presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyMaskField {
    Light,
    Curves,
    Color,
    Hsl,
    Grading,
    Lut,
    Effects,
    Geometry,
}

impl CopyMaskField {
    pub const ALL: [Self; 8] = [
        Self::Light,
        Self::Curves,
        Self::Color,
        Self::Hsl,
        Self::Grading,
        Self::Lut,
        Self::Effects,
        Self::Geometry,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Curves => "Curve",
            Self::Color => "Color",
            Self::Hsl => "HSL",
            Self::Grading => "Grade",
            Self::Lut => "LUT",
            Self::Effects => "FX",
            Self::Geometry => "Crop",
        }
    }

    pub const fn get(self, mask: CopyMask) -> bool {
        match self {
            Self::Light => mask.light,
            Self::Curves => mask.curves,
            Self::Color => mask.color,
            Self::Hsl => mask.hsl,
            Self::Grading => mask.grading,
            Self::Lut => mask.lut,
            Self::Effects => mask.effects,
            Self::Geometry => mask.geometry,
        }
    }

    pub fn toggle(self, mask: &mut CopyMask) {
        match self {
            Self::Light => mask.light = !mask.light,
            Self::Curves => mask.curves = !mask.curves,
            Self::Color => mask.color = !mask.color,
            Self::Hsl => mask.hsl = !mask.hsl,
            Self::Grading => mask.grading = !mask.grading,
            Self::Lut => mask.lut = !mask.lut,
            Self::Effects => mask.effects = !mask.effects,
            Self::Geometry => mask.geometry = !mask.geometry,
        }
    }
}

/// Export scope in the Export Modal (single photo vs batch folder export).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportScope {
    #[default]
    CurrentPhoto,
    AllInFolder,
    PickedOnly,
}

/// Decoded filmstrip thumbnail bitmap (RGBA8).
#[derive(Debug, Clone)]
pub struct ThumbImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Entry in the collapsible folder filmstrip.
#[derive(Debug, Clone)]
pub struct FilmstripItem {
    pub path: PathBuf,
    pub label: String,
    pub edited: bool,
    pub rating: u8,
    pub flag: i8, // -1 reject, 0 none, +1 pick
    pub thumb: Option<ThumbImage>,
}

/// Action requested from the native OS host shell (Win32 / Linux Wayland).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostAction {
    None,
    Redraw,
    OpenImageDialog,
    OpenLutDialog,
    ExportSaveDialog,
    BatchExportDirDialog,
    BakeLutSaveDialog,
    Quit,
}

/// Interactive hit-testable UI target recorded during layout/render.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HitTarget {
    TopOpen,
    TopZoomToggle,
    TopBeforeAfter,
    TopSplitWipe,
    TopClipping,
    TopUndo,
    TopRedo,
    TopExport,
    TopHelp,
    ToolRail(ToolCategory),
    HistogramToggleClip,
    ResetActivePanel,
    Slider(SliderId),
    LightSubTab(LightSubTab),
    CurveMode(CurveMode),
    CurveCanvas,
    CurvePreset(CurvePreset),
    ColorSubTab(ColorSubTab),
    GradingView(GradingViewMode),
    GradingWheel(GradingWheelKind),
    HslChannel(HslChannel),
    HslBwToggle,
    LutNone,
    LutBuiltin(BuiltinLut),
    LutLoadCube,
    LutBakeCube,
    LutPlacement(LutPlacement),
    AspectPreset(AspectPreset),
    RotateCcw,
    RotateCw,
    FlipH,
    FlipV,
    ResetCrop,
    AutoTone,
    AutoWb,
    CopySettings,
    PasteSettings,
    CopyMaskToggle(CopyMaskField),
    SaveUserPreset,
    ApplyBuiltinPreset(usize),
    ApplyUserPreset(usize),
    DeleteUserPreset(usize),
    SaveVersionSnapshot,
    RestoreOriginalVersion,
    RestoreVersion(usize),
    DeleteVersion(usize),
    FilmstripItem(usize),
    FilmstripArea,
    SplitDivider,
    Canvas,
    ExportScope(ExportScope),
    ExportFormat(ExportFormat),
    ExportLongEdge(Option<u32>),
    ExportQualitySlider,
    ExportConfirm,
    CloseModal,
}

/// Logical pixel hit-region paired with its `HitTarget`.
#[derive(Debug, Clone, Copy)]
pub struct HitRegion {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub target: HitTarget,
}

impl HitRegion {
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

/// Active continuous pointer drag operation.
#[derive(Debug, Clone, Copy)]
pub enum ActiveDrag {
    Slider {
        id: SliderId,
        track_x: f32,
        track_w: f32,
        start_x: f32,
        start_val: f32,
    },
    CurvePoint {
        channel: CurveChannel,
        index: usize,
        graph_x: f32,
        graph_y: f32,
        graph_w: f32,
        graph_h: f32,
    },
    GradingWheel {
        kind: GradingWheelKind,
        cx: f32,
        cy: f32,
        radius: f32,
        locked_hue: f32,
        locked_sat: f32,
    },
    ExportQuality {
        track_x: f32,
        track_w: f32,
    },
    SplitWipe {
        img_x: f32,
        img_w: f32,
    },
    Pan {
        last_x: f32,
        last_y: f32,
    },
}

/// Transient ka-suite status pill message.
#[derive(Debug, Clone)]
pub struct Toast {
    pub message: String,
    pub expires_at: Instant,
}

/// Complete darkroom editor state shared across interactive windows and offscreen screenshots.
pub struct DarkroomState {
    pub theme: ThemeMode,
    pub storage_policy: StoragePolicy,
    pub canvas_mat: CanvasMat,

    pub current_path: Option<PathBuf>,
    pub display_name: String,
    pub metadata: ImageMetadata,
    pub working: Option<WorkingImage>,
    pub preview: Option<RenderedFrame>,
    pub original_preview: Option<RenderedFrame>,

    pub recipe: EditRecipe,
    pub active_lut: Option<Lut3D>,
    pub history: UndoStack,
    pub viewport: Viewport,

    pub active_tool: ToolCategory,
    pub light_subtab: LightSubTab,
    pub curve_mode: CurveMode,
    pub selected_curve_pt: Option<usize>,
    pub color_subtab: ColorSubTab,
    pub selected_hsl: HslChannel,
    pub grading_view: GradingViewMode,
    pub active_grading_wheel: GradingWheelKind,

    pub clipboard_recipe: Option<EditRecipe>,
    pub copy_mask: CopyMask,
    pub builtin_presets: Vec<Preset>,
    pub user_presets: Vec<Preset>,
    pub active_preset_id: Option<String>,
    pub versions: Vec<NamedVersion>,
    pub rating: u8,
    pub flag: i8,

    pub show_inspector: bool,
    pub show_filmstrip: bool,
    pub show_before: bool,
    pub split_wipe: Option<f32>,
    pub show_clipping: bool,
    pub show_shortcuts: bool,
    pub show_export_modal: bool,
    pub export_options: ExportOptions,
    pub export_scope: ExportScope,

    pub filmstrip: Vec<FilmstripItem>,
    pub filmstrip_index: Option<usize>,
    pub filmstrip_scroll: f32,

    pub error_message: Option<String>,
    pub toast: Option<Toast>,

    // Pointer / hover state updated by UI input controller.
    pub pointer_x: f32,
    pub pointer_y: f32,
    pub hovered: Option<HitTarget>,
    pub drag: Option<ActiveDrag>,
    pub space_held: bool,
    pub shift_held: bool,
    pub ctrl_held: bool,
    pub last_click_time: Option<Instant>,
    pub last_click_target: Option<HitTarget>,
    pub hit_regions: Vec<HitRegion>,
    pub last_canvas_rect: (f32, f32, f32, f32),
    pub last_image_rect: (f32, f32, f32, f32),
}

impl DarkroomState {
    pub fn new(theme: ThemeMode) -> Self {
        Self {
            theme,
            storage_policy: StoragePolicy::UserStore,
            canvas_mat: CanvasMat::Theme,
            current_path: None,
            display_name: "No image open".to_string(),
            metadata: ImageMetadata::default(),
            working: None,
            preview: None,
            original_preview: None,
            recipe: EditRecipe::default(),
            active_lut: None,
            history: UndoStack::default(),
            viewport: Viewport::default(),
            active_tool: ToolCategory::Light,
            light_subtab: LightSubTab::Basic,
            curve_mode: CurveMode::Point(CurveChannel::Master),
            selected_curve_pt: None,
            color_subtab: ColorSubTab::Mix,
            selected_hsl: HslChannel::Red,
            grading_view: GradingViewMode::ThreeWay,
            active_grading_wheel: GradingWheelKind::Shadows,
            clipboard_recipe: None,
            copy_mask: CopyMask::default(),
            builtin_presets: builtin_presets(),
            user_presets: list_user_presets(),
            active_preset_id: None,
            versions: Vec::new(),
            rating: 0,
            flag: 0,
            show_inspector: true,
            show_filmstrip: false,
            show_before: false,
            split_wipe: None,
            show_clipping: false,
            show_shortcuts: false,
            show_export_modal: false,
            export_options: ExportOptions::default(),
            export_scope: ExportScope::CurrentPhoto,
            filmstrip: Vec::new(),
            filmstrip_index: None,
            filmstrip_scroll: 0.0,
            error_message: None,
            toast: None,
            pointer_x: -1.0,
            pointer_y: -1.0,
            hovered: None,
            drag: None,
            space_held: false,
            shift_held: false,
            ctrl_held: false,
            last_click_time: None,
            last_click_target: None,
            hit_regions: Vec::with_capacity(96),
            last_canvas_rect: (0.0, 0.0, 0.0, 0.0),
            last_image_rect: (0.0, 0.0, 0.0, 0.0),
        }
    }

    pub fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some(Toast {
            message: msg.into(),
            expires_at: Instant::now() + Duration::from_secs(3),
        });
    }

    /// Loads a photo from disk, restores any saved non-destructive edit record, and builds the preview.
    pub fn open_path(&mut self, path: &Path) -> Result<(), String> {
        let target = if path.is_dir() {
            let siblings = list_sibling_images(path);
            let first = siblings
                .first()
                .cloned()
                .ok_or_else(|| format!("No supported images found in '{}'", path.display()))?;
            self.populate_filmstrip(&siblings, Some(&first));
            first
        } else {
            let siblings = list_sibling_images(path);
            self.populate_filmstrip(&siblings, Some(path));
            path.to_path_buf()
        };

        let decoded = match decode_image(&target) {
            Ok(d) => d,
            Err(err) => {
                self.error_message = Some(err.clone());
                return Err(err);
            }
        };

        let name = target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Untitled")
            .to_string();

        self.load_decoded(decoded, Some(target.clone()), name);

        if let Some(saved) = load_photo_record(&target) {
            self.recipe = saved.recipe;
            self.rating = saved.rating;
            self.flag = saved.flag;
            self.versions = saved.versions;
            self.restore_lut_from_recipe();
            self.rerender_preview(false);
            if !self.recipe.is_identity() {
                self.set_toast("Restored saved edits");
            }
        }
        Ok(())
    }

    /// Loads the built-in procedural alpine-sunset demo photo (for `--screenshot` or testing).
    pub fn open_demo(&mut self, width: u32, height: u32) {
        let decoded = generate_demo_image(width, height);
        self.load_decoded(decoded, None, "Alpine_Sunset_35mm.png".to_string());
    }

    /// Populates the filmstrip with 6 graded demo thumbnails for offscreen screenshots/demos.
    pub fn populate_demo_filmstrip(&mut self) {
        let Some(ref working) = self.working else {
            return;
        };
        let specs: [(&str, Option<&str>, u8, i8); 6] = [
            ("Alpine_01.jpg", None, 5, 1),
            ("Alpine_02.jpg", Some("editorial"), 4, 1),
            ("Alpine_03.jpg", Some("cinematic"), 4, 1),
            ("Alpine_04.jpg", Some("portra"), 3, 0),
            ("Alpine_05.jpg", Some("nordic"), 2, 0),
            ("Alpine_06.jpg", Some("trix"), 0, -1),
        ];
        let mut items = Vec::with_capacity(specs.len());
        for (idx, (label, preset_id, rating, flag)) in specs.iter().enumerate() {
            let mut rec = if idx == 0 {
                self.recipe.clone()
            } else {
                preset_id
                    .and_then(|id| self.builtin_presets.iter().find(|p| p.id == id))
                    .map(|p| p.recipe.clone())
                    .unwrap_or_default()
            };
            rec.geometry = Default::default();
            let frame = render_preview(
                working,
                &rec,
                if idx == 0 {
                    self.active_lut.as_ref()
                } else {
                    None
                },
                RenderFlags {
                    fast_drag: true,
                    ..Default::default()
                },
            );
            let (tw, th, rgba) =
                downsample_rgba8_thumb(&frame.rgba, frame.width, frame.height, 96, 56);
            items.push(FilmstripItem {
                path: PathBuf::from(label),
                label: (*label).to_string(),
                edited: !rec.is_identity(),
                rating: *rating,
                flag: *flag,
                thumb: Some(ThumbImage {
                    width: tw,
                    height: th,
                    rgba,
                }),
            });
        }
        self.filmstrip = items;
        self.filmstrip_index = Some(0);
        self.rating = 5;
        self.flag = 1;
        self.show_filmstrip = true;
    }

    pub fn load_decoded(&mut self, decoded: DecodedImage, path: Option<PathBuf>, name: String) {
        let SourcePixels::Rgba8(rgba) = decoded.pixels else {
            self.error_message = Some("16-bit pixel store arrives in M3".to_string());
            return;
        };
        let working =
            WorkingImage::from_rgba8(decoded.metadata.width, decoded.metadata.height, rgba);
        self.error_message = None;
        self.current_path = path;
        self.display_name = name;
        self.metadata = decoded.metadata;
        self.working = Some(working);
        self.recipe = EditRecipe::default();
        self.active_lut = None;
        self.active_preset_id = None;
        self.versions.clear();
        self.rating = 0;
        self.flag = 0;
        self.selected_curve_pt = None;
        self.history.clear();
        self.viewport.reset_fit();
        self.show_before = false;
        self.original_preview = None;
        self.rerender_preview(false);
    }

    /// Applies one of the quick Tone Curve shapes to the active channel (or Master).
    pub fn apply_curve_preset(&mut self, preset: CurvePreset) {
        let ch = match self.curve_mode {
            CurveMode::Point(c) => c,
            CurveMode::Parametric => CurveChannel::Master,
        };
        let before = self.recipe.clone();
        let pts = match preset {
            CurvePreset::Linear => default_curve_points(),
            CurvePreset::MediumContrast => vec![
                CurvePoint::new(0.0, 0.0),
                CurvePoint::new(0.25, 0.21),
                CurvePoint::new(0.75, 0.79),
                CurvePoint::new(1.0, 1.0),
            ],
            CurvePreset::StrongContrast => vec![
                CurvePoint::new(0.0, 0.0),
                CurvePoint::new(0.25, 0.16),
                CurvePoint::new(0.75, 0.84),
                CurvePoint::new(1.0, 1.0),
            ],
            CurvePreset::FadedFilm => vec![
                CurvePoint::new(0.0, 0.06),
                CurvePoint::new(0.22, 0.20),
                CurvePoint::new(0.76, 0.81),
                CurvePoint::new(1.0, 0.96),
            ],
        };
        *self.recipe.curves.points_mut(ch) = pts;
        self.selected_curve_pt = None;
        self.history.push_snapshot(before, &self.recipe);
        self.rerender_preview(false);
        self.persist_recipe_quietly();
        self.set_toast(format!("Curve: {}", preset.label()));
    }

    /// Copies the current edit recipe to Kalab's internal clipboard (`Ctrl+Shift+C`).
    pub fn copy_settings(&mut self) {
        self.clipboard_recipe = Some(self.recipe.clone());
        self.set_toast("Copied edit settings");
    }

    /// Pastes the copied recipe into the active photo using `self.copy_mask` (`Ctrl+Shift+V`).
    pub fn paste_settings(&mut self) -> bool {
        let Some(source) = self.clipboard_recipe.clone() else {
            self.set_toast("Clipboard empty — press Ctrl+Shift+C first");
            return false;
        };
        let before = self.recipe.clone();
        self.recipe.apply_from(&source, self.copy_mask);
        self.restore_lut_from_recipe();
        self.history.push_snapshot(before, &self.recipe);
        self.rerender_preview(false);
        self.persist_recipe_quietly();
        self.set_toast("Pasted edit settings");
        true
    }

    /// Applies a built-in or user preset using its `CopyMask` (or `self.copy_mask`).
    pub fn apply_preset(&mut self, preset: &Preset) {
        let before = self.recipe.clone();
        self.recipe.apply_from(&preset.recipe, preset.mask);
        self.restore_lut_from_recipe();
        self.active_preset_id = Some(preset.id.clone());
        self.history.push_snapshot(before, &self.recipe);
        self.rerender_preview(false);
        self.persist_recipe_quietly();
        self.set_toast(format!("Applied preset: {}", preset.name));
    }

    /// Saves the current edit recipe as a reusable user `.kalab-preset.json` file.
    pub fn save_current_as_user_preset(&mut self) {
        let idx = self.user_presets.len() + 1;
        let name = if let Some(ref lut_name) = self.recipe.lut.name {
            format!("{lut_name} Look {idx}")
        } else {
            format!("Custom Look {idx}")
        };
        let id = slugify_preset_name(&name);
        let preset = Preset {
            id: id.clone(),
            name: name.clone(),
            category: "User".to_string(),
            recipe: self.recipe.clone(),
            mask: self.copy_mask,
            builtin: false,
            swatch_rgb: [0xE8, 0x26, 0x2D],
        };
        match save_user_preset(&preset) {
            Ok(_) => {
                self.user_presets.retain(|p| p.id != id);
                self.user_presets.push(preset);
                self.active_preset_id = Some(id);
                self.set_toast(format!("Saved preset: {name}"));
            }
            Err(err) => self.set_toast(err),
        }
    }

    /// Deletes a saved user preset by index.
    pub fn delete_user_preset_at(&mut self, idx: usize) {
        if idx >= self.user_presets.len() {
            return;
        }
        let removed = self.user_presets.remove(idx);
        let _ = delete_user_preset(&removed.id);
        if self.active_preset_id.as_deref() == Some(removed.id.as_str()) {
            self.active_preset_id = None;
        }
        self.set_toast(format!("Deleted preset: {}", removed.name));
    }

    /// Saves the current edit state as a named snapshot in the Versions panel.
    pub fn save_named_version(&mut self) {
        let n = self.versions.len() + 1;
        let name = format!("Version {n}");
        let created_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        self.versions.push(NamedVersion {
            name: name.clone(),
            created_unix,
            recipe: self.recipe.clone(),
        });
        self.persist_recipe_quietly();
        self.set_toast(format!("Saved {name}"));
    }

    /// Restores a saved named version (recorded on the Undo stack).
    pub fn restore_version(&mut self, idx: usize) {
        let Some(ver) = self.versions.get(idx).cloned() else {
            return;
        };
        let before = self.recipe.clone();
        self.recipe = ver.recipe;
        self.restore_lut_from_recipe();
        self.history.push_snapshot(before, &self.recipe);
        self.rerender_preview(false);
        self.persist_recipe_quietly();
        self.set_toast(format!("Restored {}", ver.name));
    }

    /// Restores the neutral unedited baseline (recorded on the Undo stack).
    pub fn restore_original_version(&mut self) {
        let before = self.recipe.clone();
        self.recipe = EditRecipe::default();
        self.active_lut = None;
        self.active_preset_id = None;
        self.history.push_snapshot(before, &self.recipe);
        self.rerender_preview(false);
        self.persist_recipe_quietly();
        self.set_toast("Restored Original");
    }

    /// Deletes a saved named version by index.
    pub fn delete_version(&mut self, idx: usize) {
        if idx >= self.versions.len() {
            return;
        }
        let removed = self.versions.remove(idx);
        self.persist_recipe_quietly();
        self.set_toast(format!("Removed {}", removed.name));
    }

    /// Updates star rating (`0..=5`) for the active photo and persists immediately.
    pub fn set_current_rating(&mut self, rating: u8) {
        let r = rating.min(5);
        self.rating = r;
        if let Some(idx) = self.filmstrip_index
            && let Some(item) = self.filmstrip.get_mut(idx)
        {
            item.rating = r;
        }
        self.persist_recipe_quietly();
        if r == 0 {
            self.set_toast("Cleared rating");
        } else {
            self.set_toast(format!("Rated {r} ★"));
        }
    }

    /// Updates Pick (`+1`), Reject (`-1`), or Unflagged (`0`) curation flag and persists immediately.
    pub fn set_current_flag(&mut self, flag: i8) {
        let f = flag.clamp(-1, 1);
        self.flag = f;
        if let Some(idx) = self.filmstrip_index
            && let Some(item) = self.filmstrip.get_mut(idx)
        {
            item.flag = f;
        }
        self.persist_recipe_quietly();
        let label = match f {
            1 => "Flagged as Pick",
            -1 => "Flagged as Reject",
            _ => "Cleared flag",
        };
        self.set_toast(label);
    }

    /// Loads an external `.cube` 3D LUT file and activates it on the current recipe.
    pub fn load_lut_file(&mut self, path: &Path) -> Result<(), String> {
        let lut = load_cube_lut(path)?;
        let before = self.recipe.clone();
        self.recipe.lut.name = Some(lut.title.clone());
        self.recipe.lut.path = Some(path.to_string_lossy().to_string());
        if self.recipe.lut.intensity <= 0.0 {
            self.recipe.lut.intensity = 100.0;
        }
        self.active_lut = Some(lut);
        self.history.push_snapshot(before, &self.recipe);
        self.rerender_preview(false);
        self.persist_recipe_quietly();
        self.set_toast(format!(
            "Loaded LUT: {}",
            self.recipe.lut.name.as_deref().unwrap_or(".cube")
        ));
        Ok(())
    }

    /// Activates one of the built-in procedural film LUTs.
    pub fn apply_builtin_lut(&mut self, kind: BuiltinLut) {
        let before = self.recipe.clone();
        let lut = Lut3D::builtin(kind);
        self.recipe.lut.name = Some(kind.label().to_string());
        self.recipe.lut.path = Some(format!("builtin:{}", kind.label()));
        if self.recipe.lut.intensity <= 0.0 {
            self.recipe.lut.intensity = 100.0;
        }
        self.active_lut = Some(lut);
        self.history.push_snapshot(before, &self.recipe);
        self.rerender_preview(false);
        self.persist_recipe_quietly();
        self.set_toast(format!("Applied LUT: {}", kind.label()));
    }

    pub fn clear_lut(&mut self) {
        let before = self.recipe.clone();
        self.recipe.lut.name = None;
        self.recipe.lut.path = None;
        self.active_lut = None;
        self.history.push_snapshot(before, &self.recipe);
        self.rerender_preview(false);
        self.persist_recipe_quietly();
        self.set_toast("Cleared active LUT");
    }

    /// Bakes all active Light/Curves/Color/HSL/Grading/LUT edits into a `33x33x33` `.cube` file on disk.
    pub fn export_baked_lut(&mut self, out_path: &Path) -> Result<(), String> {
        let title = format!("Kalab - {}", self.display_name);
        let lut = bake_cube_lut(title, 33, &self.recipe, self.active_lut.as_ref());
        kalab_codec::recipe_io::save_cube_lut(out_path, &lut)?;
        self.set_toast(format!("Exported 33³ LUT: {}", out_path.display()));
        Ok(())
    }

    /// Exports the full-resolution (or resized) edited image to `out_path`.
    pub fn export_current_image(&mut self, out_path: &Path) -> Result<(), String> {
        let Some(ref working) = self.working else {
            return Err("No image loaded to export".to_string());
        };
        let frame = render_export(
            working,
            &self.recipe,
            self.active_lut.as_ref(),
            self.export_options.max_long_edge,
        );
        encode_image(
            out_path,
            frame.width,
            frame.height,
            &frame.rgba,
            self.export_options,
        )?;
        self.show_export_modal = false;
        self.set_toast(format!(
            "Exported {}×{} ({})",
            frame.width,
            frame.height,
            out_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("file")
        ));
        Ok(())
    }

    /// Batch exports matching filmstrip photos (`AllInFolder` or `PickedOnly`) into `out_dir`.
    pub fn batch_export_to_dir(&mut self, out_dir: &Path) -> Result<usize, String> {
        let ext = match self.export_options.format {
            ExportFormat::Jpeg => "jpg",
            ExportFormat::Png => "png",
        };
        let candidates: Vec<(usize, PathBuf)> = self
            .filmstrip
            .iter()
            .enumerate()
            .filter(|(_, item)| match self.export_scope {
                ExportScope::PickedOnly => item.flag > 0,
                ExportScope::AllInFolder | ExportScope::CurrentPhoto => true,
            })
            .map(|(i, item)| (i, item.path.clone()))
            .collect();

        if candidates.is_empty() {
            return Err("No matching photos in filmstrip for batch export".to_string());
        }

        let mut exported = 0usize;
        for (idx, path) in candidates {
            let is_active = self.filmstrip_index == Some(idx);
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("photo");
            let out_path = out_dir.join(format!("{stem}_kalab.{ext}"));

            if is_active && let Some(ref working) = self.working {
                let frame = render_export(
                    working,
                    &self.recipe,
                    self.active_lut.as_ref(),
                    self.export_options.max_long_edge,
                );
                encode_image(
                    &out_path,
                    frame.width,
                    frame.height,
                    &frame.rgba,
                    self.export_options,
                )?;
                exported += 1;
                continue;
            }

            let Ok(decoded) = decode_image(&path) else {
                continue;
            };
            let SourcePixels::Rgba8(rgba) = decoded.pixels else {
                continue;
            };
            let working =
                WorkingImage::from_rgba8(decoded.metadata.width, decoded.metadata.height, rgba);
            let recipe = load_photo_record(&path)
                .map(|r| r.recipe)
                .unwrap_or_default();
            let lut = load_lut_for_recipe(&recipe);
            let frame = render_export(
                &working,
                &recipe,
                lut.as_ref(),
                self.export_options.max_long_edge,
            );
            encode_image(
                &out_path,
                frame.width,
                frame.height,
                &frame.rgba,
                self.export_options,
            )?;
            exported += 1;
        }

        self.show_export_modal = false;
        self.set_toast(format!("Batch exported {exported} photos"));
        Ok(exported)
    }

    /// Re-renders the interactive preview buffer (plus original comparison buffer if needed).
    pub fn rerender_preview(&mut self, fast_drag: bool) {
        let Some(ref working) = self.working else {
            self.preview = None;
            return;
        };
        let ignore_crop = self.active_tool == ToolCategory::Crop;
        let flags = RenderFlags {
            fast_drag,
            show_clipping: self.show_clipping,
            ignore_crop,
            bypass_edits: self.show_before && self.split_wipe.is_none(),
        };
        self.preview = Some(render_preview(
            working,
            &self.recipe,
            self.active_lut.as_ref(),
            flags,
        ));

        if self.split_wipe.is_some() {
            let orig_flags = RenderFlags {
                fast_drag,
                show_clipping: false,
                ignore_crop,
                bypass_edits: true,
            };
            self.original_preview = Some(render_preview(working, &self.recipe, None, orig_flags));
        }

        if let Some(idx) = self.filmstrip_index
            && let Some(item) = self.filmstrip.get_mut(idx)
        {
            item.edited = !self.recipe.is_identity();
            if !fast_drag && let Some(ref prev) = self.preview {
                let (tw, th, rgba) =
                    downsample_rgba8_thumb(&prev.rgba, prev.width, prev.height, 96, 56);
                item.thumb = Some(ThumbImage {
                    width: tw,
                    height: th,
                    rgba,
                });
            }
        }
    }

    /// Percentile-based Auto Tone solver (Lightroom Mobile `Auto` button).
    pub fn apply_auto_tone(&mut self) {
        let Some(ref working) = self.working else {
            return;
        };
        let before = self.recipe.clone();
        let mut lumas: Vec<f32> = working
            .proxy
            .pixels
            .iter()
            .step_by(4)
            .map(|&rgb| kalab_core::color::linear_luma(rgb))
            .collect();
        if lumas.is_empty() {
            return;
        }
        lumas.sort_by(|a, b| a.total_cmp(b));
        let p = |q: f32| -> f32 {
            let i = ((lumas.len() - 1) as f32 * q).round() as usize;
            lumas[i.min(lumas.len() - 1)]
        };

        let p02 = p(0.02);
        let p50 = p(0.50).max(0.01);
        let p98 = p(0.98);

        let target_ev = (0.20 / p50).log2().clamp(-1.5, 1.5);
        self.recipe.light.exposure = (target_ev * 20.0).round() / 20.0;
        self.recipe.light.highlights = if p98 > 0.78 { -28.0 } else { 8.0 };
        self.recipe.light.shadows = if p02 < 0.025 { 24.0 } else { 4.0 };
        self.recipe.light.contrast = 14.0;
        self.recipe.light.whites = 10.0;
        self.recipe.light.blacks = -8.0;
        self.recipe.color.vibrance = 14.0;
        self.recipe.clamp_in_place();

        self.history.push_snapshot(before, &self.recipe);
        self.rerender_preview(false);
        self.persist_recipe_quietly();
        self.set_toast("Applied Auto Tone");
    }

    /// Gray-world Auto White Balance solver.
    pub fn apply_auto_wb(&mut self) {
        let Some(ref working) = self.working else {
            return;
        };
        let before = self.recipe.clone();
        let (mut sr, mut sg, mut sb, mut n) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
        for &rgb in working.proxy.pixels.iter().step_by(4) {
            let y = kalab_core::color::linear_luma(rgb);
            if y > 0.03 && y < 0.85 {
                sr += rgb[0] as f64;
                sg += rgb[1] as f64;
                sb += rgb[2] as f64;
                n += 1.0;
            }
        }
        if n > 10.0 {
            let mr = (sr / n) as f32;
            let mg = (sg / n) as f32;
            let mb = (sb / n) as f32;
            let temp = ((mb / mr.max(1e-4)).log2() * 45.0).clamp(-45.0, 45.0);
            let tint = ((mg / ((mr + mb) * 0.5).max(1e-4)).log2() * 40.0).clamp(-35.0, 35.0);
            self.recipe.color.temp = temp.round();
            self.recipe.color.tint = tint.round();
        }
        self.history.push_snapshot(before, &self.recipe);
        self.rerender_preview(false);
        self.persist_recipe_quietly();
        self.set_toast("Applied Auto White Balance");
    }

    pub fn apply_aspect_preset(&mut self, preset: AspectPreset) {
        let before = self.recipe.clone();
        self.recipe.geometry.aspect_preset = preset;
        let (sw, sh) = if self.recipe.geometry.rotate_90 % 2 == 1 {
            (
                self.metadata.height.max(1) as f32,
                self.metadata.width.max(1) as f32,
            )
        } else {
            (
                self.metadata.width.max(1) as f32,
                self.metadata.height.max(1) as f32,
            )
        };
        let src_aspect = sw / sh;
        if let Some(target) = preset.ratio(src_aspect) {
            let (w, h) = if target > src_aspect {
                (1.0, (src_aspect / target).clamp(0.1, 1.0))
            } else {
                ((target / src_aspect).clamp(0.1, 1.0), 1.0)
            };
            self.recipe.geometry.crop = CropRect {
                x: (1.0 - w) * 0.5,
                y: (1.0 - h) * 0.5,
                w,
                h,
            };
        }
        self.history.push_snapshot(before, &self.recipe);
        self.rerender_preview(false);
        self.persist_recipe_quietly();
    }

    pub fn persist_recipe_quietly(&self) {
        if let Some(ref path) = self.current_path {
            let record = PhotoEditRecord {
                recipe: self.recipe.clone(),
                rating: self.rating,
                flag: self.flag,
                versions: self.versions.clone(),
            };
            let _ = save_photo_record(path, &record, self.storage_policy);
        }
    }

    pub fn restore_lut_from_recipe(&mut self) {
        self.active_lut = load_lut_for_recipe(&self.recipe);
    }

    fn populate_filmstrip(&mut self, paths: &[PathBuf], active: Option<&Path>) {
        // Reuse existing thumbnails if browsing within the same directory.
        let same_dir = self.filmstrip.len() == paths.len()
            && self
                .filmstrip
                .iter()
                .zip(paths.iter())
                .all(|(item, p)| &item.path == p);
        if same_dir {
            self.filmstrip_index = active.and_then(|a| paths.iter().position(|p| p == a));
            return;
        }

        self.filmstrip = paths
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let label = p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("photo")
                    .to_string();
                let saved = load_photo_record(p);
                let (edited, rating, flag) = match saved {
                    Some(rec) => (!rec.recipe.is_identity(), rec.rating, rec.flag),
                    None => (false, 0, 0),
                };
                // Decode up to 24 crisp thumbnails eagerly so folder open stays fast.
                let thumb = if i < 24 {
                    decode_thumbnail(p, 96, 56)
                        .ok()
                        .map(|(w, h, rgba)| ThumbImage {
                            width: w,
                            height: h,
                            rgba,
                        })
                } else {
                    None
                };
                FilmstripItem {
                    path: p.clone(),
                    label,
                    edited,
                    rating,
                    flag,
                    thumb,
                }
            })
            .collect();
        self.filmstrip_index = active.and_then(|a| paths.iter().position(|p| p == a));
        self.filmstrip_scroll = 0.0;
        if self.filmstrip.len() > 1 {
            self.show_filmstrip = true;
        }
    }

    pub fn navigate_filmstrip(&mut self, delta: isize) -> bool {
        if self.filmstrip.is_empty() {
            return false;
        }
        let len = self.filmstrip.len() as isize;
        let cur = self.filmstrip_index.unwrap_or(0) as isize;
        let next = (cur + delta).rem_euclid(len) as usize;
        if Some(next) == self.filmstrip_index {
            return false;
        }
        let next_path = self.filmstrip[next].path.clone();
        self.open_path(&next_path).is_ok()
    }

    /// Count of photos marked as Pick (`flag > 0`) in the current filmstrip.
    pub fn picked_count(&self) -> usize {
        self.filmstrip.iter().filter(|item| item.flag > 0).count()
    }
}

/// Restores a `Lut3D` referenced by a recipe (either `builtin:...` or a `.cube` file path).
pub fn load_lut_for_recipe(recipe: &EditRecipe) -> Option<Lut3D> {
    let p = recipe.lut.path.as_deref()?;
    if let Some(name) = p.strip_prefix("builtin:") {
        for kind in BuiltinLut::ALL {
            if kind.label() == name {
                return Some(Lut3D::builtin(kind));
            }
        }
        None
    } else {
        load_cube_lut(Path::new(p)).ok()
    }
}
