//! Photo files around the editor: opening, folder strip, autosave, presets, versions, LUTs, export.

use std::env;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use enki_codec::recipe_io::{
    PhotoEditRecord, delete_user_preset, list_user_presets, load_cube_lut, load_photo_record,
    preset_from_json, record_stamp, save_cube_lut, save_photo_record, save_user_preset,
    write_atomic,
};
use enki_codec::xmp::{from_xmp, to_xmp};
use enki_codec::{
    DecodedImage, EncodePixels, ExportFormat, ExportOptions, INCOMPLETE, ImageFormat,
    ImageMetadata, RAW_EXTENSIONS, SourcePixels, decode_image, decode_preview, downsample_rgb8,
    encode_image, expand_name_template, generate_demo_image, list_sibling_images, shrink_rgb8,
    unique_export_path,
};
use enki_core::local::WbPreset;
use enki_core::lut::{BuiltinLut, Lut3D};
use enki_core::preset::{Preset, slugify_preset_name};
use enki_core::recipe::{AspectPreset, CopyMask, CropRect, EditRecipe, NamedVersion};
use enki_core::storage::StoragePolicy;
use enki_engine::{
    ExportPixels, ExportSettings, OutputGamut, RenderCache, RenderedFrame, SourceData, SourceImage,
    SourceSpace, WorkingImage, auto_tone, auto_white_balance, bake_cube_lut, export_dims,
    render_export, render_thumbnail,
};

use crate::jobs::{Curation, Done, Loaded, Recent};
use crate::state::{
    DarkroomState, Dialog, DialogKind, DialogSpec, ExportRun, ExportScope, FilmstripItem, Peek,
    ThumbImage,
};
use crate::tools::aspect_crop;
use crate::{FILM_ITEM_W, ToolCategory};

const THUMB: (u32, u32) = (220, 116);
const THUMB_JOBS: usize = 2;
/// Thumbnails kept on each side of the visible part of the strip.
const THUMB_KEEP: usize = 120;
/// Decoded neighbours kept in memory besides the open photo.
const RECENT_BYTES: usize = 80 << 20;

/// One decode at a time per kind, so holding an arrow key does not decode every photo passed.
static DECODE_GATES: [Mutex<()>; 2] = [Mutex::new(()), Mutex::new(())];

fn source_from(decoded: DecodedImage) -> SourceImage {
    SourceImage {
        width: decoded.metadata.width,
        height: decoded.metadata.height,
        data: match decoded.pixels {
            SourcePixels::Rgb8(d) => SourceData::Rgb8(d),
            SourcePixels::Rgb16(d) => SourceData::Rgb16(d),
        },
        space: if decoded.wide_gamut {
            SourceSpace::DisplayP3
        } else {
            SourceSpace::Srgb
        },
    }
}

pub fn working_from(decoded: DecodedImage) -> WorkingImage {
    WorkingImage::new(source_from(decoded))
}

fn load(decoded: DecodedImage, embedded: bool) -> Box<Loaded> {
    let metadata = decoded.metadata.clone();
    Box::new(Loaded {
        is_raw: decoded.format == ImageFormat::Raw,
        working: working_from(decoded),
        metadata,
        embedded,
    })
}

fn is_raw(path: &Path) -> bool {
    ImageFormat::from_path(path) == Some(ImageFormat::Raw)
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn has_ext(path: &Path, ext: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

fn frame_thumb(f: &RenderedFrame) -> ThumbImage {
    let at = |i: usize| f.rgba[i / 3 * 4 + i % 3];
    let (width, height, rgb) = downsample_rgb8(at, f.width, f.height, THUMB.0, THUMB.1);
    ThumbImage { width, height, rgb }
}

fn make_thumb(path: &Path) -> Option<ThumbImage> {
    let decoded = decode_preview(path).or_else(|| decode_image(path).ok())?;
    let recipe = load_photo_record(path)
        .map(|r| r.recipe)
        .unwrap_or_default();
    if recipe.is_identity() {
        let (width, height, rgb) = shrink_rgb8(&decoded, THUMB.0, THUMB.1);
        return Some(ThumbImage { width, height, rgb });
    }
    let (w, h, rgb) = shrink_rgb8(&decoded, 640, 640);
    drop(decoded);
    let small = WorkingImage::from_rgb8(w, h, rgb);
    let lut = load_lut_for_recipe(&recipe).ok().flatten();
    Some(frame_thumb(&render_thumbnail(
        &small,
        &recipe,
        lut.as_ref(),
    )))
}

/// Restores the LUT a recipe refers to; `Ok(None)` when it uses none.
pub fn load_lut_for_recipe(recipe: &EditRecipe) -> Result<Option<Lut3D>, String> {
    let Some(p) = recipe.lut.path.as_deref() else {
        return Ok(None);
    };
    if let Some(name) = p.strip_prefix("builtin:") {
        return BuiltinLut::ALL
            .into_iter()
            .find(|k| k.label() == name)
            .map(|k| Some(Lut3D::builtin(k)))
            .ok_or_else(|| format!("Unknown built-in LUT '{name}'"));
    }
    load_cube_lut(Path::new(p)).map(Some)
}

enum ExportSource {
    Open(Box<WorkingImage>, Box<ImageMetadata>),
    File(PathBuf),
}

struct ExportItem {
    source: ExportSource,
    name: String,
    rating: u8,
    /// Unsaved edits of the open photo; other photos use their stored record.
    recipe: Option<EditRecipe>,
}

enum ExportTarget {
    File(PathBuf),
    Folder(PathBuf),
}

/// Decodes, renders, and writes one photo. Returns the written path and size.
fn export_one(
    item: ExportItem,
    seq: usize,
    target: &ExportTarget,
    options: &ExportOptions,
) -> Result<(PathBuf, u32, u32), String> {
    let (mut image, meta, recipe, rating) = match item.source {
        ExportSource::Open(image, meta) => {
            (*image, *meta, item.recipe.unwrap_or_default(), item.rating)
        }
        ExportSource::File(path) => {
            let record = load_photo_record(&path).unwrap_or_default();
            let decoded = decode_image(&path)?;
            let meta = decoded.metadata.clone();
            let recipe = item.recipe.unwrap_or(record.recipe);
            (
                working_from(decoded),
                meta,
                recipe,
                item.rating.max(record.rating),
            )
        }
    };
    if meta.incomplete && matches!(target, ExportTarget::Folder(_)) {
        return Err(INCOMPLETE.to_string());
    }
    let lut = load_lut_for_recipe(&recipe)?;
    write_export(
        &mut image,
        &meta.exif,
        &recipe,
        lut.as_ref(),
        options,
        |size| match target {
            ExportTarget::File(p) => p.clone(),
            ExportTarget::Folder(dir) => {
                let stem =
                    expand_name_template(&options.name_template, &item.name, seq, size, rating);
                unique_export_path(dir, &stem, options.format.extension())
            }
        },
    )
}

/// Renders at full quality and encodes to the path `name` picks for the final size.
pub fn write_export(
    image: &mut WorkingImage,
    exif: &[u8],
    recipe: &EditRecipe,
    lut: Option<&Lut3D>,
    options: &ExportOptions,
    name: impl FnOnce((u32, u32)) -> PathBuf,
) -> Result<(PathBuf, u32, u32), String> {
    let settings = ExportSettings {
        max_long_edge: options.max_long_edge,
        sixteen_bit: options.sixteen_bit && options.format.supports_16_bit(),
        gamut: if options.display_p3 {
            OutputGamut::DisplayP3
        } else {
            OutputGamut::Srgb
        },
    };
    let frame = render_export(image, recipe, lut, settings);
    let path = name((frame.width, frame.height));
    let pixels = match &frame.pixels {
        ExportPixels::Rgb8(d) => EncodePixels::Rgb8(d),
        ExportPixels::Rgb16(d) => EncodePixels::Rgb16(d),
    };
    encode_image(&path, frame.width, frame.height, pixels, options, exif)?;
    Ok((path, frame.width, frame.height))
}

impl DarkroomState {
    // --- Opening photos ---

    /// Opens a photo or the first photo of a folder.
    pub fn open_path(&mut self, path: &Path) -> Result<(), String> {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let siblings = list_sibling_images(&path);
        let target = if path.is_dir() {
            siblings
                .first()
                .cloned()
                .ok_or_else(|| format!("No photos found in '{}'.", file_name(&path)))?
        } else if !path.exists() {
            return Err(format!("'{}' does not exist.", path.display()));
        } else if !path.is_file() {
            return Err(format!("'{}' is not a file.", path.display()));
        } else {
            path
        };
        self.set_strip(siblings, &target);
        self.show_photo(target);
        Ok(())
    }

    /// Opens a hand-picked set as the filmstrip.
    pub fn open_many(&mut self, paths: &[PathBuf]) -> Result<(), String> {
        let list: Vec<PathBuf> = paths
            .iter()
            .filter(|p| p.is_file())
            .map(|p| std::path::absolute(p).unwrap_or_else(|_| p.clone()))
            .collect();
        match (paths, list.first().cloned()) {
            ([only], _) => self.open_path(only),
            (_, Some(first)) => {
                self.set_strip(list, &first);
                self.show_photo(first);
                Ok(())
            }
            _ => Err("None of those files could be opened.".to_string()),
        }
    }

    /// [`Self::open_path`] for interactive use: failures become an on-screen message.
    pub fn open_or_report(&mut self, paths: &[PathBuf]) {
        if let Err(e) = self.open_many(paths) {
            self.report(e);
        }
    }

    pub fn report(&mut self, message: impl Into<String>) {
        if self.working.is_some() {
            self.set_toast(message);
        } else {
            self.error_message = Some(message.into());
        }
    }

    fn show_photo(&mut self, path: PathBuf) {
        self.finish_drag();
        self.flush_save();
        self.stash_current();

        let saved = record_stamp(&path);
        let record = load_photo_record(&path).unwrap_or_default();
        self.reset_photo(file_name(&path));
        self.record_stamp = saved;
        self.recipe = record.recipe;
        self.rating = record.rating;
        self.flag = record.flag;
        self.versions = record.versions;
        self.current_path = Some(path.clone());
        self.sync_lut();
        self.sync_strip_item();

        let stamp = modified(&path);
        if let Some(i) = self
            .recent
            .iter()
            .position(|r| r.path == path && r.modified == stamp)
        {
            let photo = self.recent.remove(i);
            self.reopen(photo);
        } else if self.prefetching.as_ref() != Some(&path) {
            self.start_decode(path);
        }
        self.on_wake();
    }

    fn reset_photo(&mut self, name: String) {
        self.ticket += 1;
        self.latest.store(self.ticket, Ordering::Relaxed);
        self.display_name = name;
        self.current_path = None;
        self.metadata = Default::default();
        self.is_raw = false;
        self.loading = true;
        self.working = None;
        self.pristine = None;
        self.preview = None;
        self.original_preview = None;
        self.detail = None;
        self.cache = RenderCache::default();
        self.original_cache = RenderCache::default();
        self.dirty = None;
        self.recipe = EditRecipe::default();
        self.active_lut = None;
        self.lut_key = None;
        self.peek = None;
        self.active_preset_id = None;
        self.versions.clear();
        self.rating = 0;
        self.flag = 0;
        self.history.clear();
        self.viewport.reset_fit();
        self.show_before = false;
        self.selected_curve_pt = None;
        self.selected_mask = None;
        self.selected_component = 0;
        self.selected_heal = None;
        self.selected_point = 0;
        self.picker = None;
        self.tat = None;
        self.place_pending = false;
        self.text_edit = None;
        self.error_message = None;
        self.save_due = None;
        self.record_stamp = None;
        self.crop_before = None;
        self.preset_thumbs.clear();
        self.preset_thumbs_stale = true;
        if self.active_tool == ToolCategory::Crop {
            self.active_tool = ToolCategory::Light;
        }
    }

    fn start_decode(&self, path: PathBuf) {
        let (ticket, latest) = (self.ticket, self.latest.clone());
        self.jobs.run(move |out| {
            let raw = is_raw(&path);
            if raw && let Some(p) = decode_preview(&path) {
                out.send(Done::Image {
                    ticket,
                    result: Ok(load(p, true)),
                });
            }
            let _gate = DECODE_GATES[raw as usize]
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if latest.load(Ordering::Relaxed) != ticket {
                return;
            }
            out.send(Done::Image {
                ticket,
                result: decode_image(&path).map(|d| load(d, false)),
            });
        });
    }

    /// Makes decoded pixels the editable photo.
    pub fn install(&mut self, loaded: Loaded) {
        self.loading = loaded.embedded;
        self.is_raw = loaded.is_raw;
        self.metadata = loaded.metadata;
        self.pristine = Some(loaded.working.clone());
        self.working = Some(loaded.working);
        self.cache = RenderCache::default();
        self.original_cache = RenderCache::default();
        self.original_preview = None;
        self.preset_thumbs_stale = true;
        self.error_message = None;
        if self.metadata.incomplete {
            self.set_toast(INCOMPLETE);
        }
        self.invalidate(false);
        if !loaded.embedded {
            self.prefetch_neighbour();
        }
    }

    fn reopen(&mut self, photo: Recent) {
        self.install(Loaded {
            working: WorkingImage::from_shared(photo.source),
            metadata: photo.metadata,
            is_raw: photo.is_raw,
            embedded: false,
        });
    }

    /// Keeps the photo being left so stepping back is instant.
    fn stash_current(&mut self) {
        if let (Some(path), Some(image), false) = (
            self.current_path.clone(),
            self.pristine.take(),
            self.loading,
        ) {
            self.remember(Recent {
                modified: modified(&path),
                path,
                source: image.source,
                metadata: self.metadata.clone(),
                is_raw: self.is_raw,
            });
        }
    }

    fn remember(&mut self, photo: Recent) {
        self.recent.retain(|r| r.path != photo.path);
        self.recent.push(photo);
        while self.recent.iter().map(|r| r.source.bytes()).sum::<usize>() > RECENT_BYTES {
            self.recent.remove(0);
        }
    }

    fn neighbour(&self, delta: isize) -> Option<usize> {
        let n = self.filmstrip.len();
        let i = self.filmstrip_index?;
        (n > 1).then(|| (i as isize + delta).rem_euclid(n as isize) as usize)
    }

    fn prefetch_neighbour(&mut self) {
        if !self.jobs.is_async() || self.prefetching.is_some() {
            return;
        }
        let Some(i) = self.neighbour(if self.nav_back { -1 } else { 1 }) else {
            return;
        };
        let path = self.filmstrip[i].path.clone();
        let current = self.working.as_ref().map_or(0, |w| w.source.bytes());
        if is_raw(&path) || current > RECENT_BYTES || self.recent.iter().any(|r| r.path == path) {
            return;
        }
        self.prefetching = Some(path.clone());
        self.jobs.run(move |out| {
            let stamp = modified(&path);
            let photo = decode_image(&path).ok().map(|d| {
                Box::new(Recent {
                    path: path.clone(),
                    modified: stamp,
                    metadata: d.metadata.clone(),
                    is_raw: d.format == ImageFormat::Raw,
                    source: Arc::new(source_from(d)),
                })
            });
            out.send(Done::Prefetched { path, photo });
        });
    }

    pub fn navigate_filmstrip(&mut self, delta: isize) -> bool {
        let Some(i) = self.neighbour(delta) else {
            return false;
        };
        self.nav_back = delta < 0;
        self.goto_photo(i)
    }

    pub fn goto_photo(&mut self, index: usize) -> bool {
        let Some(item) = self.filmstrip.get(index) else {
            return false;
        };
        if self.filmstrip_index == Some(index) {
            return false;
        }
        let path = item.path.clone();
        if !path.is_file() {
            self.set_toast(format!("{} is no longer there", file_name(&path)));
            return true;
        }
        self.filmstrip_index = Some(index);
        self.reveal_active = true;
        self.show_photo(path);
        true
    }

    // --- Demo photo ---

    pub fn open_demo(&mut self, width: u32, height: u32) {
        self.reset_photo("Alpine_Sunset_35mm.png".to_string());
        self.install(*load(generate_demo_image(width, height), false));
        self.prepare(1.0);
    }

    /// Six graded copies of the demo photo for screenshots.
    pub fn populate_demo_filmstrip(&mut self) {
        let Some(working) = &self.working else {
            return;
        };
        let specs: [(&str, u8, i8); 6] = [
            ("", 5, 1),
            ("editorial", 4, 1),
            ("cinematic", 4, 1),
            ("portra", 3, 0),
            ("nordic", 2, 0),
            ("trix", 0, -1),
        ];
        let items = specs.iter().enumerate().map(|(i, &(id, rating, flag))| {
            let recipe = if i == 0 {
                self.recipe.clone()
            } else {
                let preset = self.builtin_presets.iter().find(|p| p.id == id);
                preset.map(|p| p.recipe.clone()).unwrap_or_default()
            };
            let lut = load_lut_for_recipe(&recipe).ok().flatten();
            FilmstripItem {
                label: format!("Alpine_{:02}.jpg", i + 1),
                edited: !recipe.is_identity(),
                rating,
                flag,
                thumb: Some(frame_thumb(&render_thumbnail(
                    working,
                    &recipe,
                    lut.as_ref(),
                ))),
                requested: true,
                ..Default::default()
            }
        });
        self.filmstrip = items.collect();
        self.filmstrip_index = Some(0);
        self.rating = 5;
        self.flag = 1;
        self.show_filmstrip = true;
    }

    // --- Filmstrip ---

    fn set_strip(&mut self, paths: Vec<PathBuf>, active: &Path) {
        let index = paths.iter().position(|p| p == active);
        self.reveal_active = true;
        let same = self.filmstrip.len() == paths.len()
            && self.filmstrip.iter().zip(&paths).all(|(i, p)| i.path == *p);
        self.filmstrip_index = index;
        if same {
            return;
        }
        self.folder_ticket += 1;
        self.thumbs_running = 0;
        self.filmstrip = paths
            .iter()
            .map(|p| FilmstripItem {
                path: p.clone(),
                label: file_name(p),
                ..Default::default()
            })
            .collect();
        self.filmstrip_scroll = 0.0;
        if self.filmstrip.len() > 1 {
            self.show_filmstrip = true;
        }
        let folder = self.folder_ticket;
        self.jobs.run(move |out| {
            let items = paths
                .iter()
                .enumerate()
                .filter_map(|(index, p)| {
                    let r = load_photo_record(p)?;
                    Some(Curation {
                        index,
                        edited: !r.recipe.is_identity(),
                        rating: r.rating,
                        flag: r.flag,
                    })
                })
                .collect();
            out.send(Done::Curation { folder, items });
        });
    }

    /// Items currently on screen in a strip `width` wide.
    pub fn visible_items(&self) -> std::ops::Range<usize> {
        let first = (self.filmstrip_scroll / FILM_ITEM_W).max(0.0) as usize;
        let count = (self.strip_width / FILM_ITEM_W).ceil() as usize + 1;
        let n = self.filmstrip.len();
        first.min(n)..(first + count).min(n)
    }

    /// Starts thumbnail work for visible items and forgets thumbnails far off screen.
    pub(crate) fn request_thumbs(&mut self) {
        if !self.show_filmstrip || self.strip_width <= 0.0 {
            return;
        }
        let seen = self.visible_items();
        let keep = seen.start.saturating_sub(THUMB_KEEP)..seen.end + THUMB_KEEP;
        for (i, item) in self.filmstrip.iter_mut().enumerate() {
            if !keep.contains(&i) && item.thumb.is_some() {
                item.thumb = None;
                item.requested = false;
            }
        }
        let folder = self.folder_ticket;
        for index in seen {
            if self.thumbs_running >= THUMB_JOBS {
                return;
            }
            let item = &mut self.filmstrip[index];
            if item.requested {
                continue;
            }
            item.requested = true;
            self.thumbs_running += 1;
            let path = item.path.clone();
            self.jobs.run(move |out| {
                let thumb = catch_unwind(AssertUnwindSafe(|| make_thumb(&path)));
                out.send(Done::Thumb {
                    folder,
                    index,
                    thumb: thumb.ok().flatten(),
                });
            });
            if !self.jobs.is_async() {
                self.on_wake();
            }
        }
    }

    pub(crate) fn update_active_thumb(&mut self) {
        let edited = !self.recipe.is_identity();
        if let (Some(frame), Some(item)) = (
            &self.preview,
            self.filmstrip_index.and_then(|i| self.filmstrip.get_mut(i)),
        ) {
            item.thumb = Some(frame_thumb(frame));
            item.requested = true;
            item.edited = edited;
        }
    }

    fn sync_strip_item(&mut self) {
        let edited = !self.recipe.is_identity();
        if let Some(item) = self.filmstrip_index.and_then(|i| self.filmstrip.get_mut(i)) {
            item.rating = self.rating;
            item.flag = self.flag;
            item.edited = edited;
            item.touched = true;
        }
    }

    pub fn picked_count(&self) -> usize {
        self.filmstrip.iter().filter(|i| i.flag > 0).count()
    }

    pub fn selected_count(&self) -> usize {
        self.filmstrip.iter().filter(|i| i.selected).count()
    }

    pub fn set_current_rating(&mut self, rating: u8) {
        if !self.has_photo() {
            return;
        }
        self.rating = rating.min(5);
        self.sync_strip_item();
        self.mark_unsaved();
        self.set_toast(match self.rating {
            0 => "Cleared rating".to_string(),
            r => format!("Rated {r} ★"),
        });
    }

    pub fn set_current_flag(&mut self, flag: i8) {
        if !self.has_photo() {
            return;
        }
        self.flag = flag.clamp(-1, 1);
        self.sync_strip_item();
        self.mark_unsaved();
        self.set_toast(match self.flag {
            1 => "Flagged as Pick",
            -1 => "Flagged as Reject",
            _ => "Cleared flag",
        });
    }

    // --- Background results ---

    /// Applies finished background work; returns whether to repaint.
    pub fn on_wake(&mut self) -> bool {
        let mut any = false;
        while let Some(done) = self.jobs.next() {
            self.apply(done);
            any = true;
        }
        any
    }

    fn apply(&mut self, done: Done) {
        match done {
            Done::Image { ticket, result } if ticket == self.ticket => match result {
                Ok(l) => self.install(*l),
                Err(e) if self.working.is_some() => {
                    self.loading = false;
                    self.set_toast(format!("Showing the camera preview only. {e}"));
                }
                Err(e) => {
                    self.loading = false;
                    self.error_message = Some(e);
                }
            },
            Done::Image { .. } => {}
            Done::Prefetched { path, photo } => {
                self.prefetching = None;
                let wanted = self.current_path.as_ref() == Some(&path) && self.working.is_none();
                match photo {
                    Some(p) if wanted => self.reopen(*p),
                    None if wanted => self.start_decode(path),
                    Some(p) => self.remember(*p),
                    None => {}
                }
            }
            Done::Curation { folder, items } if folder == self.folder_ticket => {
                for c in items {
                    if let Some(i) = self.filmstrip.get_mut(c.index).filter(|i| !i.touched) {
                        i.edited = c.edited;
                        i.rating = c.rating;
                        i.flag = c.flag;
                    }
                }
            }
            Done::Curation { .. } => {}
            Done::Thumb {
                folder,
                index,
                thumb,
            } if folder == self.folder_ticket => {
                self.thumbs_running = self.thumbs_running.saturating_sub(1);
                if let Some(item) = self.filmstrip.get_mut(index)
                    && (item.thumb.is_none() || thumb.is_some())
                    && self.filmstrip_index != Some(index)
                {
                    item.thumb = thumb;
                } else if let Some(item) = self.filmstrip.get_mut(index)
                    && item.thumb.is_none()
                {
                    item.thumb = thumb;
                }
            }
            Done::Thumb { .. } => {}
            Done::PresetThumbs { ticket, thumbs } => {
                self.preset_thumbs_running = false;
                if ticket == self.ticket {
                    self.preset_thumbs = thumbs;
                }
            }
            Done::ExportStep { ok } => {
                if let Some(run) = &mut self.export_run {
                    run.done += 1;
                    run.failed += usize::from(!ok);
                }
            }
            Done::ExportFinished { message } => {
                self.export_run = None;
                self.set_toast(message);
            }
            Done::Dialog(dialog, path) => {
                if let Some(p) = path {
                    self.dialog_result(dialog, p);
                }
            }
            Done::Dropped(paths) => self.accept_dropped(&paths),
            Done::Notice(m) => self.report(m),
        }
    }

    /// Photos, folders, `.cube` LUTs, `.xmp` settings, or presets dropped on the window.
    pub fn accept_dropped(&mut self, paths: &[PathBuf]) {
        let Some(first) = paths.first() else {
            return;
        };
        let result = if has_ext(first, "cube") {
            self.load_lut_file(first)
        } else if has_ext(first, "xmp") {
            self.import_xmp(first)
        } else if has_ext(first, "json") {
            self.import_preset(first)
        } else {
            self.open_many(paths)
        };
        if let Err(e) = result {
            self.report(e);
        }
    }

    // --- Autosave ---

    /// Writes pending edits now. Returns `true` when a failure message needs painting.
    pub fn flush_save(&mut self) -> bool {
        if self.save_due.is_none() {
            return false;
        }
        self.sync_record();
        self.save_due = None;
        let Some(path) = self.current_path.clone() else {
            return false;
        };
        let record = PhotoEditRecord {
            recipe: self.recipe.clone(),
            rating: self.rating,
            flag: self.flag,
            versions: self.versions.clone(),
        };
        if record == PhotoEditRecord::default() && load_photo_record(&path).is_none() {
            return false;
        }
        match save_photo_record(&path, &record, self.config.storage) {
            Ok(_) => {
                self.record_stamp = record_stamp(&path);
                false
            }
            Err(e) => {
                self.set_toast(format!("Edits were not saved: {e}"));
                true
            }
        }
    }

    /// Picks up edits and presets saved by another Enki process; returns whether to repaint.
    pub fn sync_from_disk(&mut self) -> bool {
        let presets = self.sync_presets();
        self.sync_record() || presets
    }

    fn sync_record(&mut self) -> bool {
        let Some(path) = self.current_path.clone() else {
            return false;
        };
        let stamp = record_stamp(&path);
        if stamp == self.record_stamp {
            return false;
        }
        self.record_stamp = stamp;
        let Some(record) = load_photo_record(&path) else {
            return false;
        };
        if self.save_due.is_some() || self.drag.is_some() || self.history.has_pending() {
            // Edits in progress win; the other process's result stays available as a version.
            for v in record.versions {
                match self.versions.iter_mut().find(|mine| mine.name == v.name) {
                    Some(mine) if v.created_unix > mine.created_unix => *mine = v,
                    Some(_) => {}
                    None => self.versions.push(v),
                }
            }
            self.mark_unsaved();
            return true;
        }
        self.rating = record.rating;
        self.flag = record.flag;
        self.versions = record.versions;
        self.peek = None;
        if self.working.is_none() {
            self.recipe = record.recipe;
            self.sync_lut();
        } else if self.recipe != record.recipe {
            let before = std::mem::replace(&mut self.recipe, record.recipe);
            self.history.push_snapshot(before, &self.recipe);
            self.active_preset_id = None;
            self.recipe_changed();
            self.save_due = None;
            self.set_toast("Edited outside this window. Undo to go back");
        }
        self.sync_strip_item();
        self.invalidate(false);
        true
    }

    fn sync_presets(&mut self) -> bool {
        if self.text_edit.is_some() {
            return false;
        }
        let saved = list_user_presets();
        let known = |p| self.user_presets.contains(p);
        if saved.len() == self.user_presets.len() && saved.iter().all(known) {
            return false;
        }
        self.user_presets = saved;
        self.peek = None;
        self.preset_thumbs_stale = true;
        self.invalidate(false);
        true
    }

    pub fn toggle_sidecar(&mut self) {
        let sidecar = self.config.storage != StoragePolicy::Sidecar;
        self.config.storage = if sidecar {
            StoragePolicy::Sidecar
        } else {
            StoragePolicy::UserStore
        };
        self.mark_unsaved();
        let saved = self.save_config();
        if !self.flush_save() && saved {
            self.set_toast(if sidecar {
                "Edits are now saved next to your photos"
            } else {
                "Edits are now saved in Enki's own folder"
            });
        }
    }

    pub fn save_config(&mut self) -> bool {
        if !self.jobs.is_async() {
            return true;
        }
        match self.config.save() {
            Ok(()) => true,
            Err(e) => {
                self.set_toast(e);
                false
            }
        }
    }

    // --- Copy, paste, presets, versions ---

    pub fn copy_settings(&mut self) {
        if self.working.is_none() {
            return;
        }
        self.clipboard_recipe = Some(self.recipe.clone());
        self.set_toast("Copied edit settings");
    }

    pub fn paste_settings(&mut self) {
        let Some(source) = self.clipboard_recipe.clone() else {
            self.set_toast("Nothing copied yet. Press Ctrl+Shift+C first");
            return;
        };
        let mask = self.copy_mask;
        self.edit(|r| r.apply_from(&source, mask));
        self.set_toast("Pasted edit settings");
    }

    /// Built-in presets first, then the user's own.
    pub fn preset_at(&self, user: bool, index: usize) -> Option<&Preset> {
        if user {
            self.user_presets.get(index)
        } else {
            self.builtin_presets.get(index)
        }
    }

    pub fn apply_preset(&mut self, preset: &Preset) {
        self.edit(|r| r.apply_from(&preset.recipe, preset.mask));
        self.active_preset_id = Some(preset.id.clone());
        self.set_toast(format!("Applied preset: {}", preset.name));
    }

    fn unique_preset(&self, base: &str) -> (String, String) {
        let taken = |id: &str, name: &str| {
            self.user_presets
                .iter()
                .chain(&self.builtin_presets)
                .any(|p| p.id == id || p.name == name)
        };
        let (mut name, mut n) = (base.to_string(), 1);
        while taken(&slugify_preset_name(&name), &name) {
            n += 1;
            name = format!("{base} {n}");
        }
        let slug = slugify_preset_name(&name);
        (slug, name)
    }

    pub fn save_current_as_user_preset(&mut self) {
        let base = match &self.recipe.lut.name {
            Some(lut) => format!("{lut} Look"),
            None => "My Preset".to_string(),
        };
        let (id, name) = self.unique_preset(&base);
        let mut recipe = EditRecipe::default();
        recipe.apply_from(&self.recipe, self.copy_mask);
        self.store_preset(Preset {
            id,
            name,
            category: "User".to_string(),
            recipe,
            mask: self.copy_mask,
            builtin: false,
            swatch_rgb: [0xE8, 0x26, 0x2D],
        });
    }

    fn store_preset(&mut self, preset: Preset) {
        match save_user_preset(&preset) {
            Ok(_) => {
                self.set_toast(format!("Saved preset: {}", preset.name));
                self.active_preset_id = Some(preset.id.clone());
                self.user_presets.push(preset);
                self.preset_thumbs_stale = true;
            }
            Err(e) => self.set_toast(e),
        }
    }

    fn import_preset(&mut self, path: &Path) -> Result<(), String> {
        let text = fs::read_to_string(path)
            .map_err(|e| format!("Cannot read '{}': {e}", path.display()))?;
        let mut preset = preset_from_json(&text)?;
        (preset.id, preset.name) = self.unique_preset(&preset.name);
        preset.builtin = false;
        self.store_preset(preset);
        Ok(())
    }

    pub fn rename_user_preset(&mut self, index: usize, name: &str) {
        let name = name.trim();
        let Some(p) = self.user_presets.get_mut(index) else {
            return;
        };
        if name.is_empty() || p.name == name {
            return;
        }
        let old = std::mem::replace(&mut p.name, name.to_string());
        if let Err(e) = save_user_preset(p) {
            p.name = old;
            self.set_toast(e);
        }
    }

    pub fn delete_user_preset_at(&mut self, index: usize) {
        let Some(p) = self.user_presets.get(index) else {
            return;
        };
        if let Err(e) = delete_user_preset(&p.id) {
            self.set_toast(e);
            return;
        }
        let removed = self.user_presets.remove(index);
        if self.active_preset_id.as_ref() == Some(&removed.id) {
            self.active_preset_id = None;
        }
        self.peek = None;
        self.preset_thumbs_stale = true;
        self.invalidate(false);
        self.set_toast(format!("Deleted preset: {}", removed.name));
    }

    /// Re-renders preset cards for the open photo while the Presets panel is showing.
    pub(crate) fn refresh_preset_thumbs(&mut self) {
        if self.active_tool != ToolCategory::Presets
            || !self.preset_thumbs_stale
            || self.preset_thumbs_running
            || self.drag.is_some()
        {
            return;
        }
        let Some(image) = self.working.clone() else {
            return;
        };
        self.preset_thumbs_stale = false;
        self.preset_thumbs_running = true;
        let ticket = self.ticket;
        let recipes: Vec<EditRecipe> = self
            .builtin_presets
            .iter()
            .chain(&self.user_presets)
            .map(|p| {
                let mut r = self.recipe.clone();
                r.apply_from(&p.recipe, p.mask);
                r.clamp_in_place();
                r
            })
            .collect();
        self.jobs.run(move |out| {
            let thumbs = recipes
                .iter()
                .map(|r| {
                    let lut = load_lut_for_recipe(r).ok().flatten();
                    frame_thumb(&render_thumbnail(&image, r, lut.as_ref()))
                })
                .collect();
            out.send(Done::PresetThumbs { ticket, thumbs });
        });
        if !self.jobs.is_async() {
            self.on_wake();
        }
    }

    pub fn save_named_version(&mut self) {
        if self.working.is_none() {
            return;
        }
        let n = 1 + self
            .versions
            .iter()
            .filter_map(|v| v.name.strip_prefix("Version ")?.parse::<usize>().ok())
            .max()
            .unwrap_or(0);
        let created_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        self.versions.push(NamedVersion {
            name: format!("Version {n}"),
            created_unix,
            recipe: self.recipe.clone(),
        });
        self.mark_unsaved();
        self.set_toast(format!("Saved Version {n}"));
    }

    pub fn restore_version(&mut self, index: usize) {
        if let Some(v) = self.versions.get(index).cloned() {
            self.edit(|r| *r = v.recipe);
            self.set_toast(format!("Restored {}", v.name));
        }
    }

    pub fn restore_original_version(&mut self) {
        self.edit(|r| *r = EditRecipe::default());
        self.active_preset_id = None;
        self.set_toast("Restored Original");
    }

    pub fn delete_version(&mut self, index: usize) {
        if index < self.versions.len() {
            let v = self.versions.remove(index);
            self.peek = None;
            self.invalidate(false);
            self.mark_unsaved();
            self.set_toast(format!("Removed {}", v.name));
        }
    }

    /// Previews a look on the canvas while the pointer rests on its card.
    pub fn set_peek(&mut self, recipe: Option<EditRecipe>) {
        let next = recipe.filter(|r| *r != self.recipe);
        if next.as_ref() == self.peek.as_ref().map(|p| &p.recipe) {
            return;
        }
        self.peek = next.map(|recipe| Peek {
            lut: load_lut_for_recipe(&recipe).ok().flatten(),
            recipe,
        });
        self.invalidate(false);
    }

    // --- LUTs ---

    /// Loads the LUT the recipe names, if it is not already active.
    pub fn sync_lut(&mut self) {
        if self.recipe.lut.path == self.lut_key {
            return;
        }
        self.lut_key.clone_from(&self.recipe.lut.path);
        match load_lut_for_recipe(&self.recipe) {
            Ok(lut) => self.active_lut = lut,
            Err(_) => {
                self.active_lut = None;
                let name = self.recipe.lut.name.clone().unwrap_or_default();
                self.set_toast(format!("LUT file missing: {name}"));
            }
        }
    }

    pub fn load_lut_file(&mut self, path: &Path) -> Result<(), String> {
        if self.working.is_none() {
            return Err("Open a photo before loading a LUT.".to_string());
        }
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let lut = load_cube_lut(&path)?;
        let name = if lut.title.trim().is_empty() {
            file_name(&path.with_extension(""))
        } else {
            lut.title.clone()
        };
        let key = path.to_string_lossy().into_owned();
        self.lut_key = Some(key.clone());
        self.active_lut = Some(lut);
        self.use_lut(name, key);
        Ok(())
    }

    fn use_lut(&mut self, name: String, key: String) {
        self.set_toast(format!("Applied LUT: {name}"));
        self.edit(|r| {
            r.lut.name = Some(name);
            r.lut.path = Some(key);
            if r.lut.intensity <= 0.0 {
                r.lut.intensity = 100.0;
            }
        });
        self.invalidate(false);
    }

    pub fn apply_builtin_lut(&mut self, kind: BuiltinLut) {
        if self.working.is_some() {
            self.use_lut(
                kind.label().to_string(),
                format!("builtin:{}", kind.label()),
            );
        }
    }

    pub fn clear_lut(&mut self) {
        self.edit(|r| (r.lut.name, r.lut.path) = (None, None));
    }

    pub fn export_baked_lut(&mut self, out: &Path) -> Result<(), String> {
        let out = with_extension(out, "cube");
        let title = format!("Enki - {}", self.display_name);
        let lut = bake_cube_lut(title, 33, &self.recipe, self.active_lut.as_ref());
        save_cube_lut(&out, &lut)?;
        self.set_toast(format!("Saved LUT {}", file_name(&out)));
        Ok(())
    }

    // --- Auto and aspect ---

    pub fn apply_auto_tone(&mut self) {
        if let Some(w) = &self.working {
            let light = auto_tone(w);
            self.edit(|r| r.light = light);
            self.set_toast("Applied Auto Tone");
        }
    }

    pub fn apply_wb_preset(&mut self, preset: WbPreset) {
        let Some(w) = &self.working else {
            return;
        };
        let (temp, tint) = preset.values().unwrap_or_else(|| auto_white_balance(w));
        self.edit(|r| (r.color.temp, r.color.tint) = (temp, tint));
        self.set_toast(format!("White balance: {}", preset.label()));
    }

    pub fn apply_aspect_preset(&mut self, preset: AspectPreset) {
        let frame = self.frame_aspect();
        self.edit(|r| {
            r.geometry.aspect_preset = preset;
            r.geometry.crop = match preset.ratio(frame) {
                Some(target) => aspect_crop(target, frame),
                None if preset == AspectPreset::Original => CropRect::default(),
                None => r.geometry.crop,
            };
        });
        self.aspect_locked = preset != AspectPreset::Free;
    }

    // --- XMP ---

    pub fn import_xmp(&mut self, path: &Path) -> Result<(), String> {
        if self.working.is_none() {
            return Err("Open a photo before importing settings.".to_string());
        }
        let text = fs::read_to_string(path)
            .map_err(|e| format!("Cannot read '{}': {e}", path.display()))?;
        let (recipe, rating) = from_xmp(&text)?;
        let mask = CopyMask {
            geometry: true,
            lut: false,
            ..CopyMask::default()
        };
        self.edit(|r| r.apply_from(&recipe, mask));
        if let Some(r) = rating {
            self.set_current_rating(r);
        }
        self.set_toast(format!("Imported {}", file_name(path)));
        Ok(())
    }

    fn export_xmp(&mut self, path: &Path) -> Result<(), String> {
        let path = with_extension(path, "xmp");
        write_atomic(&path, to_xmp(&self.recipe, self.rating).as_bytes())
            .map_err(|e| format!("Cannot write '{}': {e}", path.display()))?;
        self.set_toast(format!("Saved {}", file_name(&path)));
        Ok(())
    }

    // --- Export ---

    /// Output size of the open photo with the current export settings.
    pub fn export_size(&self) -> Option<(u32, u32)> {
        let w = self.working.as_ref()?;
        let limit = self.export_options.max_long_edge;
        Some(export_dims(w.width(), w.height(), &self.recipe, limit))
    }

    fn photo_stem(&self) -> String {
        Path::new(&self.display_name)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }

    /// Example file name for the current template.
    pub fn export_name_preview(&self) -> String {
        let size = self.export_size().unwrap_or((0, 0));
        let o = &self.export_options;
        let stem = expand_name_template(&o.name_template, &self.photo_stem(), 1, size, self.rating);
        format!("{stem}.{}", o.format.extension())
    }

    fn scope_items(&self) -> Vec<usize> {
        let keep = |i: &FilmstripItem| match self.export_scope {
            ExportScope::PickedOnly => i.flag > 0,
            ExportScope::Selected => i.selected,
            _ => true,
        };
        let items = self.filmstrip.iter().enumerate();
        items.filter(|(_, i)| keep(i)).map(|(i, _)| i).collect()
    }

    fn open_item(&self) -> Option<ExportItem> {
        let working = self.working.as_ref()?;
        let source = match &self.current_path {
            Some(p) if self.loading => ExportSource::File(p.clone()),
            _ => ExportSource::Open(Box::new(working.clone()), Box::new(self.metadata.clone())),
        };
        Some(ExportItem {
            source,
            name: self.photo_stem(),
            rating: self.rating,
            recipe: Some(self.recipe.clone()),
        })
    }

    pub fn export_current_to(&mut self, path: &Path) -> Result<(), String> {
        let mut options = self.export_options.clone();
        let path = match ExportFormat::from_path(path) {
            Some(f) => {
                options.format = f;
                path.to_path_buf()
            }
            None => with_extension(path, options.format.extension()),
        };
        if self.is_original(&path) {
            return Err("Enki never overwrites the original photo. Pick another name.".to_string());
        }
        let item = self.open_item().ok_or("No photo is open.")?;
        self.start_export(vec![item], ExportTarget::File(path), options)
    }

    fn is_original(&self, path: &Path) -> bool {
        let same = |a: &Path| match (a.canonicalize(), path.canonicalize()) {
            (Ok(a), Ok(b)) => a == b,
            _ => a == path,
        };
        self.current_path.iter().any(|p| same(p)) || self.filmstrip.iter().any(|i| same(&i.path))
    }

    pub fn batch_export_to(&mut self, dir: &Path) -> Result<(), String> {
        self.flush_save();
        let mut items = Vec::new();
        for i in self.scope_items() {
            if self.filmstrip_index == Some(i)
                && let Some(open) = self.open_item()
            {
                items.push(open);
                continue;
            }
            let f = &self.filmstrip[i];
            items.push(ExportItem {
                source: ExportSource::File(f.path.clone()),
                name: f
                    .path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into(),
                rating: f.rating,
                recipe: None,
            });
        }
        if items.is_empty() {
            return Err("No photos match this export selection.".to_string());
        }
        let options = self.export_options.clone();
        self.start_export(items, ExportTarget::Folder(dir.to_path_buf()), options)
    }

    fn start_export(
        &mut self,
        items: Vec<ExportItem>,
        target: ExportTarget,
        options: ExportOptions,
    ) -> Result<(), String> {
        if self.export_run.is_some() {
            return Err("An export is already running.".to_string());
        }
        self.finish_drag();
        self.show_export_modal = false;
        let cancel = Arc::new(AtomicBool::new(false));
        let total = items.len();
        self.export_run = Some(ExportRun {
            done: 0,
            failed: 0,
            total,
            cancel: cancel.clone(),
        });
        self.jobs.run(move |out| {
            let (mut written, mut last, mut error) = (0, None, None);
            for (i, item) in items.into_iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let name = item.name.clone();
                let one = || export_one(item, i + 1, &target, &options);
                let result = catch_unwind(AssertUnwindSafe(one))
                    .unwrap_or_else(|_| Err("the photo could not be rendered".to_string()));
                out.send(Done::ExportStep { ok: result.is_ok() });
                match result {
                    Ok(r) => {
                        written += 1;
                        last = Some(r);
                    }
                    Err(e) => error = error.or(Some(format!("{name}: {e}"))),
                }
            }
            let message = match (total, last, error) {
                (1, Some((path, w, h)), _) => {
                    format!("Exported {} at {w}×{h}", file_name(&path))
                }
                (_, _, Some(e)) if written == 0 => format!("Export failed. {e}"),
                (_, _, Some(e)) => format!("Exported {written} of {total}. {e}"),
                _ if written < total => format!("Export stopped after {written} of {total}"),
                _ => format!("Exported {written} photos"),
            };
            out.send(Done::ExportFinished { message });
        });
        if !self.jobs.is_async() {
            self.on_wake();
        }
        Ok(())
    }

    // --- Native dialogs ---

    pub fn dialog_spec(&self, dialog: Dialog) -> DialogSpec {
        let dir = self
            .current_path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .unwrap_or_else(pictures_dir);
        let stem = self.photo_stem();
        let spec = |kind, title, filter_name, extensions: &[&'static str], start| DialogSpec {
            kind,
            title,
            filter_name,
            extensions: extensions.to_vec(),
            start,
        };
        match dialog {
            Dialog::OpenImage => {
                let mut ext = vec!["jpg", "jpeg", "png", "webp", "tif", "tiff"];
                ext.extend(RAW_EXTENSIONS);
                spec(DialogKind::Open, "Open photo", "Photos", &ext, dir)
            }
            Dialog::OpenFolder => spec(DialogKind::Folder, "Open folder", "", &[], dir),
            Dialog::LoadLut => spec(
                DialogKind::Open,
                "Load LUT",
                "3D LUT (.cube)",
                &["cube"],
                dir,
            ),
            Dialog::SaveExport => {
                let f = self.export_options.format;
                let name = dir.join(self.export_name_preview());
                spec(
                    DialogKind::Save,
                    "Export photo",
                    f.label(),
                    &[f.extension()],
                    name,
                )
            }
            Dialog::BatchFolder => spec(DialogKind::Folder, "Export into folder", "", &[], dir),
            Dialog::SaveLut => {
                let name = dir.join(format!("{stem}-look.cube"));
                spec(
                    DialogKind::Save,
                    "Save look as LUT",
                    "3D LUT (.cube)",
                    &["cube"],
                    name,
                )
            }
            Dialog::ImportXmp => spec(
                DialogKind::Open,
                "Import XMP settings",
                "XMP sidecar",
                &["xmp"],
                dir,
            ),
            Dialog::SaveXmp => {
                let name = dir.join(format!("{stem}.xmp"));
                spec(
                    DialogKind::Save,
                    "Export XMP settings",
                    "XMP sidecar",
                    &["xmp"],
                    name,
                )
            }
        }
    }

    pub fn dialog_result(&mut self, dialog: Dialog, path: PathBuf) {
        let result = match dialog {
            Dialog::OpenImage | Dialog::OpenFolder => self.open_path(&path),
            Dialog::LoadLut => self.load_lut_file(&path),
            Dialog::SaveExport => self.export_current_to(&path),
            Dialog::BatchFolder => self.batch_export_to(&path),
            Dialog::SaveLut => self.export_baked_lut(&path),
            Dialog::ImportXmp => self.import_xmp(&path),
            Dialog::SaveXmp => self.export_xmp(&path),
        };
        if let Err(e) = result {
            self.report(e);
        }
    }
}

/// Appends `ext` unless the path already ends with it, keeping dots inside the name.
fn with_extension(path: &Path, ext: &str) -> PathBuf {
    if has_ext(path, ext) {
        return path.to_path_buf();
    }
    let mut name = path.as_os_str().to_os_string();
    name.push(".");
    name.push(ext);
    PathBuf::from(name)
}

fn pictures_dir() -> PathBuf {
    let home = env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let home = home.map(PathBuf::from).unwrap_or_default();
    let pictures = home.join("Pictures");
    if pictures.is_dir() { pictures } else { home }
}
