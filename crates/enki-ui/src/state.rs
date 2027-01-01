//! Platform-agnostic darkroom state: the open photo, its edits, tools, and preview rendering.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::time::{Duration, Instant, SystemTime};

use enki_codec::config::{CanvasMat, Config};
use enki_codec::recipe_io::list_user_presets;
use enki_codec::{ExportFormat, ExportOptions, ImageMetadata};
use enki_core::curve::{CurveChannel, CurvePoint};
use enki_core::history::UndoStack;
use enki_core::local::{MaskKind, MaskOp, WbPreset, temp_to_kelvin};
use enki_core::lut::{BuiltinLut, Lut3D};
use enki_core::preset::{Preset, builtin_presets};
use enki_core::recipe::{
    AspectPreset, CopyMask, CropHandle, CropRect, EditRecipe, GeometryParams, GradingWheelKind,
    HslBand, HslChannel, LutPlacement, NamedVersion, geometry_frame,
};
use enki_core::slider::{DetailField, PerspectiveField, SliderId, ToolField};
use enki_core::theme::ThemeMode;
use enki_core::viewport::Viewport;
use enki_engine::{
    RegionView, RenderCache, RenderFlags, RenderedFrame, ViewMap, WorkingImage,
    geometry_output_dims, render_preview, render_region,
};

use crate::ToolCategory;
use crate::jobs::Jobs;
use crate::paint::Area;
use crate::tools::{MaskHandle, TatMode};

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

    pub fn points(self) -> Vec<CurvePoint> {
        let pts: &[(f32, f32)] = match self {
            Self::Linear => &[(0.0, 0.0), (1.0, 1.0)],
            Self::MediumContrast => &[(0.0, 0.0), (0.25, 0.21), (0.75, 0.79), (1.0, 1.0)],
            Self::StrongContrast => &[(0.0, 0.0), (0.25, 0.16), (0.75, 0.84), (1.0, 1.0)],
            Self::FadedFilm => &[(0.0, 0.06), (0.22, 0.20), (0.76, 0.81), (1.0, 0.96)],
        };
        pts.iter().map(|&(x, y)| CurvePoint::new(x, y)).collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorSubTab {
    #[default]
    Mix,
    Point,
    Grading,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GradingViewMode {
    #[default]
    ThreeWay,
    Single(GradingWheelKind),
}

/// Groups of local sliders in the Masking panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MaskSubTab {
    #[default]
    Light,
    Color,
    Effects,
    Curve,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CropGuide {
    #[default]
    Thirds,
    Golden,
    Grid,
    Off,
}

impl CropGuide {
    pub const ALL: [Self; 4] = [Self::Thirds, Self::Golden, Self::Grid, Self::Off];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Thirds => "Thirds",
            Self::Golden => "Golden",
            Self::Grid => "Grid",
            Self::Off => "None",
        }
    }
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
    Detail,
    Optics,
    Geometry,
    Masks,
    Heals,
}

impl CopyMaskField {
    pub const ALL: [Self; 12] = [
        Self::Light,
        Self::Curves,
        Self::Color,
        Self::Hsl,
        Self::Grading,
        Self::Lut,
        Self::Effects,
        Self::Detail,
        Self::Optics,
        Self::Geometry,
        Self::Masks,
        Self::Heals,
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
            Self::Detail => "Detail",
            Self::Optics => "Optics",
            Self::Geometry => "Crop",
            Self::Masks => "Masks",
            Self::Heals => "Heal",
        }
    }

    pub fn slot(self, m: &mut CopyMask) -> &mut bool {
        match self {
            Self::Light => &mut m.light,
            Self::Curves => &mut m.curves,
            Self::Color => &mut m.color,
            Self::Hsl => &mut m.hsl,
            Self::Grading => &mut m.grading,
            Self::Lut => &mut m.lut,
            Self::Effects => &mut m.effects,
            Self::Detail => &mut m.detail,
            Self::Optics => &mut m.optics,
            Self::Geometry => &mut m.geometry,
            Self::Masks => &mut m.masks,
            Self::Heals => &mut m.heals,
        }
    }

    pub fn get(self, mut m: CopyMask) -> bool {
        *self.slot(&mut m)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportScope {
    #[default]
    CurrentPhoto,
    AllInFolder,
    PickedOnly,
    Selected,
}

/// RGB8 thumbnail bitmap.
#[derive(Debug, Clone, PartialEq)]
pub struct ThumbImage {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

/// Entry in the collapsible folder filmstrip.
#[derive(Debug, Clone, Default)]
pub struct FilmstripItem {
    pub path: PathBuf,
    pub label: String,
    pub edited: bool,
    pub rating: u8,
    /// `-1` reject, `0` none, `1` pick.
    pub flag: i8,
    pub thumb: Option<ThumbImage>,
    pub requested: bool,
    /// Ctrl-clicked for batch export.
    pub selected: bool,
    /// Curation changed here, so a late folder scan must not overwrite it.
    pub touched: bool,
}

/// File choices the native shell collects on the UI's behalf.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialog {
    OpenImage,
    OpenFolder,
    LoadLut,
    SaveExport,
    BatchFolder,
    SaveLut,
    ImportXmp,
    SaveXmp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogKind {
    Open,
    Save,
    Folder,
}

/// Everything a native shell needs to present one dialog.
#[derive(Debug, Clone)]
pub struct DialogSpec {
    pub kind: DialogKind,
    pub title: &'static str,
    pub filter_name: &'static str,
    pub extensions: Vec<&'static str>,
    /// Starting folder, plus the proposed file name when saving.
    pub start: PathBuf,
}

/// Action requested from the native OS host shell (Win32 / Linux Wayland).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostAction {
    None,
    Redraw,
    Dialog(Dialog),
    Quit,
}

/// Pointer shape matching what is under the cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorKind {
    Default,
    Pointer,
    Crosshair,
    Grab,
    Grabbing,
    ResizeH,
    ResizeV,
    ResizeNwSe,
    ResizeNeSw,
    Text,
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TextTarget {
    Slider(SliderId),
    PresetName(usize),
    VersionName(usize),
    MaskName(usize),
    ExportTemplate,
    ExportEdge,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextEdit {
    pub target: TextTarget,
    pub text: String,
    /// The next typed character replaces the whole value.
    pub fresh: bool,
}

/// One-shot sampling tools that act on the next canvas click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picker {
    WhiteBalance,
    PointColor,
    MaskColor,
    MaskLuma,
}

/// Interactive hit-testable UI target recorded during rendering.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HitTarget {
    TopOpen,
    TopZoomToggle,
    TopBeforeAfter,
    TopSplitWipe,
    TopClipping,
    TopMat,
    TopUndo,
    TopRedo,
    TopExport,
    TopHelp,
    ToolRail(ToolCategory),
    Inspector,
    InspectorScroll,
    HistogramToggleClip,
    ResetActivePanel,
    Slider(SliderId),
    SliderLabel(SliderId),
    SliderValue(SliderId),
    EditText(TextTarget),
    LightSubTab(LightSubTab),
    CurveMode(CurveMode),
    CurveCanvas,
    CurveSplit(usize),
    CurvePreset(CurvePreset),
    ColorSubTab(ColorSubTab),
    WbPreset(WbPreset),
    Pick(Picker),
    Tat(TatMode),
    GradingView(GradingViewMode),
    GradingWheel(GradingWheelKind),
    HslChannel(HslChannel),
    HslBwToggle,
    PointSwatch(usize),
    PointDelete(usize),
    LutNone,
    LutBuiltin(BuiltinLut),
    LutLoadCube,
    LutBakeCube,
    LutPlacement(LutPlacement),
    AspectPreset(AspectPreset),
    AspectLock,
    CropGuide(CropGuide),
    RotateCcw,
    RotateCw,
    FlipH,
    FlipV,
    ResetCrop,
    ResetPerspective,
    AutoTone,
    AutoWb,
    AutoCa,
    MaskAdd(MaskKind),
    MaskSelect(usize),
    MaskVisible(usize),
    MaskInvert(usize),
    MaskDuplicate(usize),
    MaskDelete(usize),
    MaskOpFor(MaskOp),
    MaskComponentAdd(MaskKind),
    ComponentSelect(usize),
    ComponentOp(usize),
    ComponentInvert(usize),
    ComponentDelete(usize),
    MaskOverlay,
    MaskSubTab(MaskSubTab),
    BrushErase(bool),
    HealMode(bool),
    HealDelete,
    HealClear,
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
    SidecarToggle,
    ImportXmp,
    ExportXmp,
    FilmstripItem(usize),
    FilmstripArea,
    SplitDivider,
    Canvas,
    ExportScope(ExportScope),
    ExportFormat(ExportFormat),
    ExportLongEdge(Option<u32>),
    ExportQualitySlider,
    ExportChroma(bool),
    ExportSixteen(bool),
    ExportP3(bool),
    ExportKeepExif,
    ExportConfirm,
    ExportCancelRun,
    ModalBody,
    CloseModal,
    DismissError,
}

/// Logical-pixel hit region paired with its target.
#[derive(Debug, Clone, Copy)]
pub struct HitRegion {
    pub area: Area,
    pub target: HitTarget,
}

/// Active continuous pointer drag.
#[derive(Debug, Clone)]
pub enum ActiveDrag {
    Slider {
        id: SliderId,
        track: Area,
        start_x: f32,
        start_val: f32,
    },
    CurvePoint {
        index: usize,
        graph: Area,
    },
    CurveSplit {
        index: usize,
        graph: Area,
    },
    GradingWheel {
        kind: GradingWheelKind,
        disc: Area,
        locked_hue: f32,
        locked_sat: f32,
    },
    ExportQuality {
        track: Area,
    },
    SplitWipe,
    Pan {
        last: [f32; 2],
    },
    Scroll {
        start_y: f32,
        start: f32,
    },
    Crop {
        handle: CropHandle,
        start: [f32; 2],
        rect: CropRect,
    },
    Rotate {
        start_angle: f32,
        start_deg: f32,
    },
    Mask {
        handle: MaskHandle,
        start: [f32; 2],
        shape: enki_core::local::MaskShape,
    },
    Brush,
    HealPaint {
        points: Vec<[f32; 2]>,
    },
    HealTarget {
        start: [f32; 2],
        points: Vec<[f32; 2]>,
        offset: [f32; 2],
    },
    HealSource {
        start: [f32; 2],
        offset: [f32; 2],
    },
    Tat {
        start_y: f32,
        weights: [f32; 8],
        bands: [HslBand; 8],
    },
}

/// Transient status pill message.
#[derive(Debug, Clone)]
pub struct Toast {
    pub message: String,
    pub expires_at: Instant,
}

/// Running background export.
#[derive(Debug, Clone)]
pub struct ExportRun {
    pub done: usize,
    pub failed: usize,
    pub total: usize,
    pub cancel: Arc<AtomicBool>,
}

/// Temporary look shown while hovering a preset or version.
#[derive(Clone)]
pub struct Peek {
    pub recipe: EditRecipe,
    pub lut: Option<Lut3D>,
}

/// Native-resolution crop of the visible canvas.
pub struct DetailView {
    pub frame: RenderedFrame,
    pub original: Option<RenderedFrame>,
    pub view: RegionView,
}

/// Complete darkroom editor state shared across interactive windows and offscreen screenshots.
pub struct DarkroomState {
    pub theme: ThemeMode,
    pub config: Config,
    pub jobs: Jobs,

    pub current_path: Option<PathBuf>,
    pub display_name: String,
    pub metadata: ImageMetadata,
    pub is_raw: bool,
    /// A decode or RAW develop is still running for the current photo.
    pub loading: bool,
    pub ticket: u64,
    pub working: Option<WorkingImage>,
    /// Shares pixels with `working` but never receives heals.
    pub pristine: Option<WorkingImage>,
    pub preview: Option<RenderedFrame>,
    pub original_preview: Option<RenderedFrame>,
    pub detail: Option<DetailView>,
    pub cache: RenderCache,
    pub original_cache: RenderCache,
    /// Pending render: `Some(true)` allows the fast-drag proxy.
    pub dirty: Option<bool>,
    pub full_cost: Duration,
    pub scale: f32,

    pub recipe: EditRecipe,
    pub active_lut: Option<Lut3D>,
    /// `recipe.lut.path` that `active_lut` was loaded from.
    pub lut_key: Option<String>,
    pub peek: Option<Peek>,
    pub history: UndoStack,
    pub viewport: Viewport,

    pub active_tool: ToolCategory,
    pub light_subtab: LightSubTab,
    pub curve_mode: CurveMode,
    pub selected_curve_pt: Option<usize>,
    pub color_subtab: ColorSubTab,
    pub selected_hsl: HslChannel,
    pub selected_point: usize,
    pub grading_view: GradingViewMode,
    pub active_grading_wheel: GradingWheelKind,
    pub picker: Option<Picker>,
    pub tat: Option<TatMode>,

    pub crop_guide: CropGuide,
    pub aspect_locked: bool,
    pub crop_before: Option<GeometryParams>,

    pub selected_mask: Option<usize>,
    pub selected_component: usize,
    pub mask_op: MaskOp,
    pub mask_subtab: MaskSubTab,
    pub show_overlay: bool,
    pub mask_alpha: bool,
    /// The next canvas drag draws the freshly added gradient.
    pub place_pending: bool,
    pub brush_erase: bool,
    pub selected_heal: Option<usize>,
    pub heal_clone: bool,
    pub tool_values: [f32; ToolField::ALL.len()],

    pub clipboard_recipe: Option<EditRecipe>,
    pub copy_mask: CopyMask,
    pub builtin_presets: Vec<Preset>,
    pub user_presets: Vec<Preset>,
    pub active_preset_id: Option<String>,
    /// Current photo rendered through each preset (built-in first), refreshed lazily.
    pub preset_thumbs: Vec<ThumbImage>,
    pub preset_thumbs_stale: bool,
    pub preset_thumbs_running: bool,
    pub versions: Vec<NamedVersion>,
    pub rating: u8,
    pub flag: i8,

    pub show_inspector: bool,
    pub inspector_scroll: f32,
    pub inspector_overflow: f32,
    pub show_filmstrip: bool,
    pub show_before: bool,
    pub before_pressed: Option<Instant>,
    pub split_wipe: Option<f32>,
    pub show_clipping: bool,
    pub show_shortcuts: bool,
    pub show_export_modal: bool,
    pub export_options: ExportOptions,
    pub export_scope: ExportScope,
    pub export_run: Option<ExportRun>,

    pub filmstrip: Vec<FilmstripItem>,
    pub folder_ticket: u64,
    pub filmstrip_index: Option<usize>,
    pub filmstrip_scroll: f32,
    pub filmstrip_overflow: f32,
    pub reveal_active: bool,
    pub thumbs_running: usize,
    pub strip_width: f32,
    /// Recently decoded neighbours with the file time they were read at.
    pub recent: Vec<crate::jobs::Recent>,
    pub prefetching: Option<PathBuf>,
    pub nav_back: bool,
    /// Newest photo ticket, visible to decode threads so stale work stops early.
    pub latest: Arc<AtomicU64>,

    pub error_message: Option<String>,
    pub toast: Option<Toast>,
    pub text_edit: Option<TextEdit>,

    pub save_due: Option<Instant>,
    /// Age of the saved edits this window last read or wrote.
    pub record_stamp: Option<SystemTime>,
    pub nudge_due: Option<Instant>,
    pub detail_due: Option<Instant>,
    pub scroll_carry: f32,
    /// The inspector scrolled just now, so the wheel keeps scrolling when a slider passes under it.
    pub scrolled_at: Option<Instant>,
    /// Closing was refused once because an export is running.
    pub quit_armed: bool,

    pub pointer: [f32; 2],
    pub hovered: Option<HitTarget>,
    pub drag: Option<ActiveDrag>,
    pub space_held: bool,
    pub shift_held: bool,
    pub ctrl_held: bool,
    pub alt_held: bool,
    pub last_click: Option<(Instant, HitTarget)>,
    pub hit_regions: Vec<HitRegion>,
    pub canvas_area: Area,
    /// Where the whole output frame sits, in logical pixels.
    pub image_area: Area,
}

const TOAST_TIME: Duration = Duration::from_millis(3200);
const DETAIL_DELAY: Duration = Duration::from_millis(110);
pub(crate) const SAVE_DELAY: Duration = Duration::from_millis(500);
pub(crate) const NUDGE_TIME: Duration = Duration::from_millis(600);
/// Full-proxy renders slower than this drop to the fast proxy while dragging.
const DRAG_BUDGET: Duration = Duration::from_millis(9);

impl DarkroomState {
    pub fn new(theme: ThemeMode) -> Self {
        Self::with_config(theme, Config::default())
    }

    pub fn with_config(theme: ThemeMode, config: Config) -> Self {
        Self {
            theme,
            config,
            jobs: Jobs::default(),
            current_path: None,
            display_name: String::new(),
            metadata: ImageMetadata::default(),
            is_raw: false,
            loading: false,
            ticket: 0,
            working: None,
            pristine: None,
            preview: None,
            original_preview: None,
            detail: None,
            cache: RenderCache::default(),
            original_cache: RenderCache::default(),
            dirty: None,
            full_cost: Duration::ZERO,
            scale: 1.0,
            recipe: EditRecipe::default(),
            active_lut: None,
            lut_key: None,
            peek: None,
            history: UndoStack::default(),
            viewport: Viewport::default(),
            active_tool: ToolCategory::Light,
            light_subtab: LightSubTab::Basic,
            curve_mode: CurveMode::Point(CurveChannel::Master),
            selected_curve_pt: None,
            color_subtab: ColorSubTab::Mix,
            selected_hsl: HslChannel::Red,
            selected_point: 0,
            grading_view: GradingViewMode::ThreeWay,
            active_grading_wheel: GradingWheelKind::Shadows,
            picker: None,
            tat: None,
            crop_guide: CropGuide::Thirds,
            aspect_locked: false,
            crop_before: None,
            selected_mask: None,
            selected_component: 0,
            mask_op: MaskOp::Add,
            mask_subtab: MaskSubTab::Light,
            show_overlay: true,
            mask_alpha: false,
            place_pending: false,
            brush_erase: false,
            selected_heal: None,
            heal_clone: false,
            tool_values: ToolField::ALL.map(|f| SliderId::Tool(f).spec().default),
            clipboard_recipe: None,
            copy_mask: CopyMask::default(),
            builtin_presets: builtin_presets(),
            user_presets: list_user_presets(),
            active_preset_id: None,
            preset_thumbs: Vec::new(),
            preset_thumbs_stale: true,
            preset_thumbs_running: false,
            versions: Vec::new(),
            rating: 0,
            flag: 0,
            show_inspector: true,
            inspector_scroll: 0.0,
            inspector_overflow: 0.0,
            show_filmstrip: false,
            show_before: false,
            before_pressed: None,
            split_wipe: None,
            show_clipping: false,
            show_shortcuts: false,
            show_export_modal: false,
            export_options: ExportOptions::default(),
            export_scope: ExportScope::CurrentPhoto,
            export_run: None,
            filmstrip: Vec::new(),
            folder_ticket: 0,
            filmstrip_index: None,
            filmstrip_scroll: 0.0,
            filmstrip_overflow: 0.0,
            reveal_active: false,
            thumbs_running: 0,
            strip_width: 0.0,
            recent: Vec::new(),
            prefetching: None,
            nav_back: false,
            latest: Arc::default(),
            error_message: None,
            toast: None,
            text_edit: None,
            save_due: None,
            record_stamp: None,
            nudge_due: None,
            detail_due: None,
            scroll_carry: 0.0,
            scrolled_at: None,
            quit_armed: false,
            pointer: [-1.0; 2],
            hovered: None,
            drag: None,
            space_held: false,
            shift_held: false,
            ctrl_held: false,
            alt_held: false,
            last_click: None,
            hit_regions: Vec::with_capacity(128),
            canvas_area: Area::default(),
            image_area: Area::default(),
        }
    }

    /// `<filename> — Enki` when a photo is open, `Enki Darkroom` otherwise.
    pub fn window_title(&self) -> String {
        if self.has_photo() {
            format!("{} — {}", self.display_name, enki_core::APP_SHORT_NAME)
        } else {
            enki_core::APP_NAME.to_string()
        }
    }

    pub fn has_photo(&self) -> bool {
        self.working.is_some() || self.current_path.is_some()
    }

    pub fn canvas_mat(&self) -> CanvasMat {
        self.config.mat
    }

    pub fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some(Toast {
            message: msg.into(),
            expires_at: Instant::now() + TOAST_TIME,
        });
    }

    // --- Slider values, including tool settings that live outside the recipe ---

    pub fn slider_value(&self, id: SliderId) -> f32 {
        match id {
            SliderId::Tool(f) => self.tool_values[f as usize],
            _ => id.get(&self.recipe),
        }
    }

    pub fn set_slider_value(&mut self, id: SliderId, v: f32) {
        let s = id.spec();
        match id {
            SliderId::Tool(f) => self.tool_values[f as usize] = v.clamp(s.min, s.max),
            _ => id.set(&mut self.recipe, v),
        }
    }

    pub fn format_slider(&self, id: SliderId) -> String {
        let v = self.slider_value(id);
        if self.is_raw && id == SliderId::Temp {
            format!("{:.0} K", temp_to_kelvin(v))
        } else {
            id.format_value(v)
        }
    }

    // --- Edits ---

    /// Applies one discrete, undoable change. Returns whether anything changed.
    pub fn edit(&mut self, change: impl FnOnce(&mut EditRecipe)) -> bool {
        if self.working.is_none() {
            return false;
        }
        self.finish_drag();
        let before = self.recipe.clone();
        change(&mut self.recipe);
        self.recipe.clamp_in_place();
        if before == self.recipe {
            return false;
        }
        self.history.push_snapshot(before, &self.recipe);
        self.recipe_changed();
        true
    }

    /// Follow-up for any committed recipe change: LUT, selections, preview, autosave.
    pub fn recipe_changed(&mut self) {
        self.sync_lut();
        let r = &self.recipe;
        self.selected_mask = self.selected_mask.filter(|&i| i < r.masks.len());
        if let Some(m) = self.selected_mask.and_then(|i| r.masks.get(i)) {
            self.selected_component = self
                .selected_component
                .min(m.components.len().saturating_sub(1));
        }
        self.selected_heal = self.selected_heal.filter(|&i| i < r.heals.len());
        self.selected_point = self
            .selected_point
            .min(r.point_colors.len().saturating_sub(1));
        self.selected_curve_pt = self
            .selected_curve_pt
            .filter(|&i| i < self.curve_points().len());
        self.peek = None;
        self.preset_thumbs_stale = true;
        self.invalidate(false);
        self.mark_unsaved();
    }

    pub fn mark_unsaved(&mut self) {
        if self.current_path.is_some() {
            self.save_due = Some(Instant::now() + SAVE_DELAY);
        }
    }

    pub fn undo(&mut self) -> bool {
        self.finish_drag();
        let changed = self.history.undo(&mut self.recipe);
        if changed {
            self.recipe_changed();
        }
        changed
    }

    pub fn redo(&mut self) -> bool {
        self.finish_drag();
        let changed = self.history.redo(&mut self.recipe);
        if changed {
            self.recipe_changed();
        }
        changed
    }

    /// Commits whatever drag or wheel nudge is still open.
    pub fn finish_drag(&mut self) {
        self.nudge_due = None;
        let drag = self.drag.take();
        if self.history.has_pending() {
            self.history.commit_transaction(&self.recipe);
            self.recipe_changed();
        } else if drag.is_some() {
            self.invalidate(false);
        }
    }

    /// Abandons the active drag, restoring the values it started from.
    pub fn cancel_drag(&mut self) -> bool {
        self.nudge_due = None;
        let had = self.drag.take().is_some();
        if self.history.rollback(&mut self.recipe) {
            self.recipe_changed();
            return true;
        }
        had
    }

    pub fn recipe_mask_curve(&self) -> bool {
        self.active_tool == ToolCategory::Masking && self.selected_mask.is_some()
    }

    /// Control points shown by the curve widget: a channel, or the selected mask's curve.
    pub fn curve_points(&self) -> &[CurvePoint] {
        if self.recipe_mask_curve()
            && let Some(m) = self.selected_mask.and_then(|i| self.recipe.masks.get(i))
        {
            return &m.curve;
        }
        match self.curve_mode {
            CurveMode::Point(ch) => self.recipe.curves.points(ch),
            CurveMode::Parametric => &[],
        }
    }

    pub fn curve_points_mut(&mut self) -> Option<&mut Vec<CurvePoint>> {
        if self.recipe_mask_curve() {
            let i = self.selected_mask?;
            return self.recipe.masks.get_mut(i).map(|m| &mut m.curve);
        }
        match self.curve_mode {
            CurveMode::Point(ch) => Some(self.recipe.curves.points_mut(ch)),
            CurveMode::Parametric => None,
        }
    }

    // --- Rendering ---

    pub fn invalidate(&mut self, fast: bool) {
        self.dirty = Some(fast && self.dirty.unwrap_or(true));
    }

    /// Geometry shown on the canvas; the crop tool always shows the whole frame.
    pub fn view_geometry(&self) -> GeometryParams {
        let mut g = self.shown_recipe().geometry;
        if self.active_tool == ToolCategory::Crop {
            g.crop = CropRect::default();
        }
        g
    }

    pub fn shown_recipe(&self) -> &EditRecipe {
        self.peek.as_ref().map_or(&self.recipe, |p| &p.recipe)
    }

    /// Output size in native pixels for the current view.
    pub fn view_dims(&self) -> Option<(u32, u32)> {
        match (&self.working, &self.preview) {
            (Some(w), _) => Some(geometry_output_dims(
                w.width(),
                w.height(),
                &self.view_geometry(),
            )),
            (None, Some(p)) => Some((p.width, p.height)),
            _ => None,
        }
    }

    /// The same size in logical pixels, where zoom `1.0` maps source to screen pixels 1:1.
    pub fn view_size(&self) -> Option<(f32, f32)> {
        self.view_dims()
            .map(|(w, h)| (w as f32 / self.scale, h as f32 / self.scale))
    }

    pub fn view_map(&self) -> Option<ViewMap> {
        let w = self.working.as_ref()?;
        Some(ViewMap::new(
            w.width(),
            w.height(),
            &self.view_geometry(),
            &self.shown_recipe().optics,
        ))
    }

    fn flags(&self, fast_drag: bool) -> RenderFlags {
        let masking = self.active_tool == ToolCategory::Masking && self.peek.is_none();
        let local_drag = matches!(
            self.drag,
            Some(ActiveDrag::Slider {
                id: SliderId::Local(..),
                ..
            })
        ) || self.nudge_due.is_some();
        let painting = matches!(self.drag, Some(ActiveDrag::Brush | ActiveDrag::Mask { .. }));
        RenderFlags {
            fast_drag,
            show_clipping: self.show_clipping,
            ignore_crop: self.active_tool == ToolCategory::Crop,
            bypass_edits: self.show_before && self.split_wipe.is_none(),
            mask_overlay: self
                .selected_mask
                .filter(|_| masking && (painting || self.show_overlay && !local_drag)),
            mask_alpha: self.mask_alpha,
            sharpen_mask: self.alt_held
                && matches!(
                    self.drag,
                    Some(ActiveDrag::Slider {
                        id: SliderId::Detail(DetailField::SharpenMasking),
                        ..
                    })
                ),
        }
    }

    /// Runs any pending render so the frame about to be painted is current.
    pub fn prepare(&mut self, scale: f32) {
        self.scale = scale;
        if let Some(fast) = self.dirty.take() {
            self.render_frame(fast);
        }
        self.refresh_preset_thumbs();
        self.request_thumbs();
        if let Some((w, h)) = self.view_size() {
            let c = self.canvas_area;
            self.viewport.clamp_pan(c.w, c.h, w, h);
            let p = self.viewport.placed_rect(c.x, c.y, c.w, c.h, w, h);
            self.image_area = Area::new(p.x, p.y, p.w, p.h);
        }
        self.refresh_detail();
    }

    fn render_frame(&mut self, fast: bool) {
        self.detail = None;
        let fast = fast && self.full_cost > DRAG_BUDGET;
        let flags = self.flags(fast);
        let (recipe, lut) = match &self.peek {
            Some(p) => (&p.recipe, p.lut.as_ref()),
            None => (&self.recipe, self.active_lut.as_ref()),
        };
        let started = Instant::now();
        let source = if flags.bypass_edits {
            &mut self.pristine
        } else {
            &mut self.working
        };
        let Some(image) = source else {
            return;
        };
        let cache = if flags.bypass_edits {
            &mut self.original_cache
        } else {
            &mut self.cache
        };
        self.preview = Some(render_preview(image, recipe, lut, flags, cache));
        if !fast && !flags.bypass_edits {
            self.full_cost = started.elapsed();
        }
        self.original_preview = None;
        if self.split_wipe.is_some()
            && let Some(p) = &mut self.pristine
        {
            let flags = RenderFlags {
                fast_drag: fast,
                ignore_crop: flags.ignore_crop,
                bypass_edits: true,
                ..Default::default()
            };
            let frame = render_preview(p, recipe, None, flags, &mut self.original_cache);
            self.original_preview = Some(frame);
        }
        let plain = !flags.show_clipping && flags.mask_overlay.is_none() && !flags.ignore_crop;
        if !fast && plain && self.peek.is_none() && !flags.bypass_edits && self.drag.is_none() {
            self.update_active_thumb();
        }
    }

    /// Visible part of the output frame when the preview proxy is too coarse for the zoom.
    fn wanted_region(&self) -> Option<RegionView> {
        let preview = self.preview.as_ref()?;
        self.working.as_ref()?;
        let s = self.scale;
        let img = self.image_area;
        let full = [
            (img.w * s).round().max(1.0) as u32,
            (img.h * s).round().max(1.0) as u32,
        ];
        let (nw, _) = self.view_dims()?;
        let coarse = full[0] as f32 > preview.width as f32 * 1.05 && nw > preview.width;
        if !coarse || self.flags(false).sharpen_mask {
            return None;
        }
        let vis = img.intersect(self.canvas_area);
        let x0 = ((vis.x - img.x) * s).floor().max(0.0) as u32;
        let y0 = ((vis.y - img.y) * s).floor().max(0.0) as u32;
        let x1 = (((vis.right() - img.x) * s).ceil() as u32).min(full[0]);
        let y1 = (((vis.bottom() - img.y) * s).ceil() as u32).min(full[1]);
        (x1 > x0 && y1 > y0).then_some(RegionView {
            full,
            rect: [x0, y0, x1 - x0, y1 - y0],
        })
    }

    fn refresh_detail(&mut self) {
        let Some(view) = self.wanted_region() else {
            self.detail = None;
            self.detail_due = None;
            return;
        };
        if self.detail.as_ref().is_some_and(|d| d.view == view) {
            self.detail_due = None;
            return;
        }
        if self
            .detail
            .as_ref()
            .is_some_and(|d| d.view.full != view.full)
        {
            self.detail = None;
        }
        if self.jobs.is_async() {
            let due = *self
                .detail_due
                .get_or_insert_with(|| Instant::now() + DETAIL_DELAY);
            if self.drag.is_some() || Instant::now() < due {
                return;
            }
        }
        self.detail_due = None;
        let flags = self.flags(false);
        let (recipe, lut) = match &self.peek {
            Some(p) => (&p.recipe, p.lut.as_ref()),
            None => (&self.recipe, self.active_lut.as_ref()),
        };
        let region = |image: &mut Option<WorkingImage>, bypass: bool, cache: &RenderCache| {
            let flags = RenderFlags {
                bypass_edits: bypass,
                mask_overlay: flags.mask_overlay.filter(|_| !bypass),
                show_clipping: flags.show_clipping && !bypass,
                ..flags
            };
            let lut = lut.filter(|_| !bypass);
            image
                .as_mut()
                .map(|w| render_region(w, recipe, lut, flags, view, cache))
        };
        let frame = if flags.bypass_edits {
            region(&mut self.pristine, true, &self.original_cache)
        } else {
            region(&mut self.working, false, &self.cache)
        };
        let original = self
            .split_wipe
            .and_then(|_| region(&mut self.pristine, true, &self.original_cache));
        self.detail = frame.map(|frame| DetailView {
            frame,
            original,
            view,
        });
    }

    // --- Timers ---

    /// Next moment `tick` has work to do; the shell sleeps until then.
    pub fn next_deadline(&self) -> Option<Instant> {
        [
            self.toast.as_ref().map(|t| t.expires_at),
            self.save_due,
            self.nudge_due,
            self.detail_due.filter(|_| self.drag.is_none()),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Runs expired timers; returns whether to repaint.
    pub fn tick(&mut self, now: Instant) -> bool {
        let due = |t: Option<Instant>| t.is_some_and(|t| t <= now);
        let mut redraw = false;
        if due(self.toast.as_ref().map(|t| t.expires_at)) {
            self.toast = None;
            redraw = true;
        }
        if due(self.nudge_due) {
            self.finish_drag();
            redraw = true;
        }
        if due(self.save_due) {
            redraw |= self.flush_save();
        }
        redraw | due(self.detail_due.filter(|_| self.drag.is_none()))
    }

    pub fn guides_visible(&self) -> bool {
        matches!(
            self.drag,
            Some(ActiveDrag::Slider {
                id: SliderId::Perspective(
                    PerspectiveField::Vertical
                        | PerspectiveField::Horizontal
                        | PerspectiveField::Aspect
                ) | SliderId::Straighten
                    | SliderId::Optics(enki_core::slider::OpticsField::Distortion),
                ..
            }) | Some(ActiveDrag::Rotate { .. })
        )
    }

    /// Current `w / h` lock for crop drags in normalized frame units.
    pub fn crop_ratio(&self) -> Option<f32> {
        if !self.aspect_locked {
            return None;
        }
        let c = self.recipe.geometry.crop;
        (c.h > 0.0).then_some(c.w / c.h)
    }

    pub fn frame_aspect(&self) -> f32 {
        let (w, h) = geometry_frame(
            self.metadata.width.max(1),
            self.metadata.height.max(1),
            &self.recipe.geometry,
        );
        w as f32 / h as f32
    }
}
