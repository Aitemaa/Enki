//! Platform-agnostic interactive darkroom state, Auto Tone solver, and hit-tested UI actions.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use enki_codec::recipe_io::{load_cube_lut, load_recipe_for_photo, save_recipe_for_photo};
use enki_codec::{
    DecodedImage, ExportFormat, ExportOptions, ImageMetadata, SourcePixels, decode_image,
    encode_image, generate_demo_image, list_sibling_images,
};
use enki_core::history::UndoStack;
use enki_core::lut::{BuiltinLut, Lut3D};
use enki_core::recipe::{AspectPreset, CropRect, EditRecipe, HslChannel, LutPlacement};
use enki_core::slider::SliderId;
use enki_core::storage::StoragePolicy;
use enki_core::theme::ThemeMode;
use enki_core::viewport::Viewport;
use enki_engine::{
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

/// Entry in the collapsible folder filmstrip.
#[derive(Debug, Clone)]
pub struct FilmstripItem {
    pub path: PathBuf,
    pub label: String,
    pub edited: bool,
    pub rating: u8,
    pub flag: i8, // -1 reject, 0 none, +1 pick
}

/// Action requested from the native OS host shell (Win32 / Linux Wayland).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostAction {
    None,
    Redraw,
    OpenImageDialog,
    OpenLutDialog,
    ExportSaveDialog,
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
    FilmstripItem(usize),
    SplitDivider,
    Canvas,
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

/// Transient status pill message.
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
    pub selected_hsl: HslChannel,
    pub show_inspector: bool,
    pub show_filmstrip: bool,
    pub show_before: bool,
    pub split_wipe: Option<f32>,
    pub show_clipping: bool,
    pub show_shortcuts: bool,
    pub show_export_modal: bool,
    pub export_options: ExportOptions,

    pub filmstrip: Vec<FilmstripItem>,
    pub filmstrip_index: Option<usize>,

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
            selected_hsl: HslChannel::Red,
            show_inspector: true,
            show_filmstrip: false,
            show_before: false,
            split_wipe: None,
            show_clipping: false,
            show_shortcuts: false,
            show_export_modal: false,
            export_options: ExportOptions::default(),
            filmstrip: Vec::new(),
            filmstrip_index: None,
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
            hit_regions: Vec::with_capacity(64),
            last_canvas_rect: (0.0, 0.0, 0.0, 0.0),
            last_image_rect: (0.0, 0.0, 0.0, 0.0),
        }
    }

    /// Formats the native OS window title: `<filename> — Enki` when a photo is open,
    /// or `Enki Darkroom` in the empty state.
    pub fn window_title(&self) -> String {
        if self.working.is_some() {
            format!("{} — {}", self.display_name, enki_core::APP_SHORT_NAME)
        } else {
            enki_core::APP_NAME.to_string()
        }
    }

    pub fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some(Toast {
            message: msg.into(),
            expires_at: Instant::now() + Duration::from_secs(3),
        });
    }

    /// Loads a photo from disk, restores any saved non-destructive edit recipe, and builds the preview.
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

        if let Some(saved) = load_recipe_for_photo(&target) {
            self.recipe = saved;
            self.restore_lut_from_recipe();
            self.rerender_preview(false);
            self.set_toast("Restored saved edits");
        }
        Ok(())
    }

    /// Loads the built-in procedural alpine-sunset demo photo (for `--screenshot` or testing).
    pub fn open_demo(&mut self, width: u32, height: u32) {
        let decoded = generate_demo_image(width, height);
        self.load_decoded(decoded, None, "Alpine_Sunset_35mm.png".to_string());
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
        self.history.clear();
        self.viewport.reset_fit();
        self.show_before = false;
        self.original_preview = None;
        self.rerender_preview(false);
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

    /// Bakes all active Light/Color/HSL/LUT edits into a `33x33x33` `.cube` file on disk.
    pub fn export_baked_lut(&mut self, out_path: &Path) -> Result<(), String> {
        let title = format!("Enki - {}", self.display_name);
        let lut = bake_cube_lut(title, 33, &self.recipe, self.active_lut.as_ref());
        enki_codec::recipe_io::save_cube_lut(out_path, &lut)?;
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
        }
    }

    /// Percentile-based Auto Tone solver (Lightroom Mobile `Auto` button).
    pub fn apply_auto_tone(&mut self) {
        let Some(ref working) = self.working else {
            return;
        };
        let before = self.recipe.clone();
        // Analyze original proxy linear luminance percentiles.
        let mut lumas: Vec<f32> = working
            .proxy
            .pixels
            .iter()
            .step_by(4)
            .map(|&rgb| enki_core::color::linear_luma(rgb))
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

        // Aim median linear luminance near ~0.20 (natural exposed middle tone).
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
            let y = enki_core::color::linear_luma(rgb);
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
            let _ = save_recipe_for_photo(path, &self.recipe, self.storage_policy);
        }
    }

    fn restore_lut_from_recipe(&mut self) {
        self.active_lut = None;
        let Some(ref p) = self.recipe.lut.path else {
            return;
        };
        if let Some(name) = p.strip_prefix("builtin:") {
            for kind in BuiltinLut::ALL {
                if kind.label() == name {
                    self.active_lut = Some(Lut3D::builtin(kind));
                    return;
                }
            }
        } else if let Ok(lut) = load_cube_lut(Path::new(p)) {
            self.active_lut = Some(lut);
        }
    }

    fn populate_filmstrip(&mut self, paths: &[PathBuf], active: Option<&Path>) {
        self.filmstrip = paths
            .iter()
            .map(|p| {
                let label = p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("photo")
                    .to_string();
                let edited = load_recipe_for_photo(p).is_some_and(|r| !r.is_identity());
                FilmstripItem {
                    path: p.clone(),
                    label,
                    edited,
                    rating: 0,
                    flag: 0,
                }
            })
            .collect();
        self.filmstrip_index = active.and_then(|a| paths.iter().position(|p| p == a));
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
}
