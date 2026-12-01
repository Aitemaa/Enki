//! Pure-Rust `tiny-skia` + Archivo darkroom renderer for Kalab (native window & offscreen PNG).

use std::time::Instant;

use kalab_codec::ExportFormat;
use kalab_core::actions::SHORTCUTS;
use kalab_core::color::hsv_to_srgb;
use kalab_core::curve::{CurveChannel, MonotoneSpline};
use kalab_core::lut::BuiltinLut;
use kalab_core::recipe::{AspectPreset, GradingWheelKind, HslChannel, LutPlacement};
use kalab_core::slider::{SliderId, SliderTrackStyle};
use kalab_core::theme::{Palette, Rgba8};
use kalab_engine::{Histogram256, RenderedFrame};
use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Paint, Path, PathBuilder, Pixmap, PixmapMut,
    Point, Rect as SkiaRect, SpreadMode, Stroke, Transform,
};

use crate::icons::{Icon, draw_icon};
use crate::state::{
    CanvasMat, ColorSubTab, CopyMaskField, CurveMode, CurvePreset, DarkroomState, ExportScope,
    GradingViewMode, HitRegion, HitTarget, LightSubTab, ThumbImage,
};
use crate::text::{FontWeight, TextRenderer};
use crate::{ToolCategory, solve_layout};

/// Reusable UI renderer holding the embedded Archivo font cache.
pub struct UiRenderer {
    text: TextRenderer,
}

impl Default for UiRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl UiRenderer {
    pub fn new() -> Self {
        Self {
            text: TextRenderer::new(),
        }
    }

    /// Renders the full Kalab darkroom UI into `pixmap` (`phys_w x phys_h`) at `scale` DPI factor,
    /// populating `state.hit_regions` in logical coordinates.
    pub fn render(&mut self, pixmap: &mut PixmapMut<'_>, scale: f32, state: &mut DarkroomState) {
        let scale = scale.max(0.5);
        let phys_w = pixmap.width();
        let phys_h = pixmap.height();
        let log_w = (phys_w as f32 / scale).round().max(1.0) as u32;
        let log_h = (phys_h as f32 / scale).round().max(1.0) as u32;

        let pal = Palette::for_mode(state.theme);
        state.hit_regions.clear();

        let layout = solve_layout(log_w, log_h, state.show_inspector, state.show_filmstrip);
        state.last_canvas_rect = (
            layout.canvas.x as f32,
            layout.canvas.y as f32,
            layout.canvas.w as f32,
            layout.canvas.h as f32,
        );

        // 1. Fill canvas backdrop.
        let canvas_bg = match state.canvas_mat {
            CanvasMat::Theme => pal.bg,
            CanvasMat::Gray18 => Rgba8::rgb(0x2E, 0x2E, 0x2E),
            CanvasMat::Black => Rgba8::rgb(0x0A, 0x0A, 0x0A),
        };
        pixmap.fill(to_color(canvas_bg));

        // 2. Central photo canvas.
        self.draw_canvas(pixmap, scale, pal, state, layout.canvas);

        // 3. Top bar.
        self.draw_top_bar(pixmap, scale, pal, state, layout.top_bar);

        // 4. Right Inspector + Vertical Tool Rail.
        if let Some(insp) = layout.inspector {
            self.draw_inspector(pixmap, scale, pal, state, insp);
        }
        if let Some(rail) = layout.tool_rail {
            self.draw_tool_rail(pixmap, scale, pal, state, rail);
        }

        // 5. Bottom Filmstrip.
        if let Some(strip) = layout.filmstrip {
            self.draw_filmstrip(pixmap, scale, pal, state, strip);
        }

        // 6. Modals & transient toast pill.
        if state.show_export_modal {
            self.draw_export_modal(pixmap, scale, pal, state, log_w as f32, log_h as f32);
        } else if state.show_shortcuts {
            self.draw_shortcuts_modal(pixmap, scale, pal, state, log_w as f32, log_h as f32);
        }

        if let Some(ref err) = state.error_message {
            self.draw_error_banner(pixmap, scale, pal, err, layout.canvas);
        } else if let Some(ref toast) = state.toast
            && Instant::now() < toast.expires_at
        {
            self.draw_toast(pixmap, scale, pal, &toast.message, layout.canvas);
        }
    }

    /// Renders an offscreen RGBA8 frame (straight alpha) for `--screenshot` PNG output.
    pub fn render_offscreen_rgba8(
        &mut self,
        width: u32,
        height: u32,
        scale: f32,
        state: &mut DarkroomState,
    ) -> Vec<u8> {
        let mut pixmap = Pixmap::new(width.max(1), height.max(1)).expect("valid pixmap dims");
        self.render(&mut pixmap.as_mut(), scale, state);
        let mut out = pixmap.take();
        // Un-premultiply RGBA for standard PNG output.
        for px in out.as_chunks_mut::<4>().0 {
            let a = px[3] as u32;
            if a > 0 && a < 255 {
                px[0] = ((px[0] as u32 * 255) / a).min(255) as u8;
                px[1] = ((px[1] as u32 * 255) / a).min(255) as u8;
                px[2] = ((px[2] as u32 * 255) / a).min(255) as u8;
            }
        }
        out
    }

    /// Renders directly into a premultiplied BGRA8 buffer (used by both Win32 DIB and Wayland `Argb8888`).
    pub fn render_into_bgra8(
        &mut self,
        dst_bgra: &mut [u8],
        phys_w: u32,
        phys_h: u32,
        scale: f32,
        state: &mut DarkroomState,
    ) {
        let Some(mut pixmap) = Pixmap::new(phys_w.max(1), phys_h.max(1)) else {
            return;
        };
        self.render(&mut pixmap.as_mut(), scale, state);
        let src = pixmap.data();
        for (s, d) in src
            .as_chunks::<4>()
            .0
            .iter()
            .zip(dst_bgra.as_chunks_mut::<4>().0.iter_mut())
        {
            d[0] = s[2]; // B
            d[1] = s[1]; // G
            d[2] = s[0]; // R
            d[3] = 255; // Opaque A
        }
    }

    fn draw_top_bar(
        &mut self,
        pixmap: &mut PixmapMut<'_>,
        s: f32,
        pal: &Palette,
        state: &mut DarkroomState,
        rect: crate::Rect,
    ) {
        let w = rect.w as f32;
        let h = rect.h as f32;
        fill_rect(pixmap, 0.0, 0.0, w * s, h * s, pal.panel);
        fill_rect(pixmap, 0.0, (h - 1.0) * s, w * s, 1.0 * s, pal.line);

        // Mini split-K icon tile on top-left.
        draw_mini_kalab_mark(pixmap, 12.0 * s, 8.0 * s, 22.0 * s, pal);

        // Open button next to mark.
        let open_x = 42.0;
        let open_w = 26.0;
        let open_hov = state.hovered == Some(HitTarget::TopOpen);
        if open_hov {
            fill_rounded_rect(
                pixmap,
                open_x * s,
                6.0 * s,
                open_w * s,
                26.0 * s,
                7.0 * s,
                pal.surface_2,
            );
        }
        draw_icon(
            pixmap,
            Icon::FolderOpen,
            (open_x + 5.0) * s,
            11.0 * s,
            16.0 * s,
            if open_hov { pal.text } else { pal.muted },
            1.75,
        );
        state.hit_regions.push(HitRegion {
            x: open_x,
            y: 6.0,
            w: open_w,
            h: 26.0,
            target: HitTarget::TopOpen,
        });

        // Filename & EXIF summary.
        let title_x = 76.0;
        self.text.draw(
            pixmap,
            &state.display_name,
            title_x * s,
            23.0 * s,
            FontWeight::SemiBold,
            12.5 * s,
            pal.text,
        );
        let name_w = self
            .text
            .measure(&state.display_name, FontWeight::SemiBold, 12.5 * s)
            / s;

        if state.working.is_some() {
            let meta_line = state.metadata.summary_line();
            let meta_x = title_x + name_w + 12.0;
            if meta_x + 120.0 < w - 340.0 {
                self.text.draw(
                    pixmap,
                    &meta_line,
                    meta_x * s,
                    22.5 * s,
                    FontWeight::Regular,
                    11.0 * s,
                    pal.muted,
                );
            }
        }

        // Right-aligned action cluster.
        let mut rx = w - 12.0;

        // Export button (ka-suite signature lit/red pill).
        let exp_w = 78.0;
        rx -= exp_w;
        let exp_hov = state.hovered == Some(HitTarget::TopExport);
        let exp_bg = if exp_hov || state.show_export_modal {
            pal.red
        } else {
            pal.lit
        };
        let exp_fg = if exp_hov || state.show_export_modal {
            Rgba8::rgb(0xFF, 0xFF, 0xFF)
        } else {
            pal.on_lit
        };
        fill_rounded_rect(
            pixmap,
            rx * s,
            6.0 * s,
            exp_w * s,
            26.0 * s,
            8.0 * s,
            exp_bg,
        );
        draw_icon(
            pixmap,
            Icon::Export,
            (rx + 9.0) * s,
            12.0 * s,
            14.0 * s,
            exp_fg,
            1.8,
        );
        self.text.draw(
            pixmap,
            "Export",
            (rx + 27.0) * s,
            23.0 * s,
            FontWeight::Medium,
            11.5 * s,
            exp_fg,
        );
        state.hit_regions.push(HitRegion {
            x: rx,
            y: 6.0,
            w: exp_w,
            h: 26.0,
            target: HitTarget::TopExport,
        });

        rx -= 8.0;

        // Help (`?`) button.
        let help_w = 26.0;
        rx -= help_w;
        draw_top_icon_btn(
            pixmap,
            s,
            pal,
            state,
            rx,
            help_w,
            Icon::Help,
            state.show_shortcuts,
            true,
            HitTarget::TopHelp,
        );

        rx -= 6.0;

        // Redo & Undo buttons.
        let btn_w = 26.0;
        rx -= btn_w;
        draw_top_icon_btn(
            pixmap,
            s,
            pal,
            state,
            rx,
            btn_w,
            Icon::Redo,
            false,
            state.history.can_redo(),
            HitTarget::TopRedo,
        );
        rx -= btn_w + 2.0;
        draw_top_icon_btn(
            pixmap,
            s,
            pal,
            state,
            rx,
            btn_w,
            Icon::Undo,
            false,
            state.history.can_undo(),
            HitTarget::TopUndo,
        );

        // Divider hairline.
        rx -= 8.0;
        fill_rect(pixmap, rx * s, 10.0 * s, 1.0 * s, 18.0 * s, pal.line);
        rx -= 8.0;

        // Clipping (`J`), Split Wipe (`Y`), Before/After (`\`).
        rx -= btn_w;
        draw_top_icon_btn(
            pixmap,
            s,
            pal,
            state,
            rx,
            btn_w,
            Icon::Clipping,
            state.show_clipping,
            true,
            HitTarget::TopClipping,
        );
        rx -= btn_w + 3.0;
        draw_top_icon_btn(
            pixmap,
            s,
            pal,
            state,
            rx,
            btn_w,
            Icon::SplitWipe,
            state.split_wipe.is_some(),
            true,
            HitTarget::TopSplitWipe,
        );
        rx -= btn_w + 3.0;
        draw_top_icon_btn(
            pixmap,
            s,
            pal,
            state,
            rx,
            btn_w,
            Icon::BeforeAfter,
            state.show_before,
            true,
            HitTarget::TopBeforeAfter,
        );

        // Zoom percentage pill.
        rx -= 8.0;
        let zoom_label = if let Some(ref frame) = state.preview {
            let z = state.viewport.effective_zoom(
                state.last_canvas_rect.2,
                state.last_canvas_rect.3,
                frame.width as f32,
                frame.height as f32,
            );
            if state.viewport.fit {
                format!("Fit · {}%", (z * 100.0).round() as u32)
            } else {
                format!("{}%", (z * 100.0).round() as u32)
            }
        } else {
            "Fit".to_string()
        };
        let zoom_w = 68.0;
        rx -= zoom_w;
        let z_hov = state.hovered == Some(HitTarget::TopZoomToggle);
        fill_rounded_rect(
            pixmap,
            rx * s,
            6.0 * s,
            zoom_w * s,
            26.0 * s,
            8.0 * s,
            if z_hov { pal.surface_2 } else { pal.surface },
        );
        stroke_rounded_rect(
            pixmap,
            rx * s,
            6.0 * s,
            zoom_w * s,
            26.0 * s,
            8.0 * s,
            pal.line,
            1.0 * s,
        );
        self.text.draw_center(
            pixmap,
            &zoom_label,
            (rx + zoom_w * 0.5) * s,
            22.5 * s,
            FontWeight::Medium,
            10.5 * s,
            pal.text,
        );
        state.hit_regions.push(HitRegion {
            x: rx,
            y: 6.0,
            w: zoom_w,
            h: 26.0,
            target: HitTarget::TopZoomToggle,
        });
    }

    fn draw_canvas(
        &mut self,
        pixmap: &mut PixmapMut<'_>,
        s: f32,
        pal: &Palette,
        state: &mut DarkroomState,
        rect: crate::Rect,
    ) {
        let cx = rect.x as f32;
        let cy = rect.y as f32;
        let cw = rect.w as f32;
        let ch = rect.h as f32;

        state.hit_regions.push(HitRegion {
            x: cx,
            y: cy,
            w: cw,
            h: ch,
            target: HitTarget::Canvas,
        });

        let Some(ref edited) = state.preview else {
            // Empty state card.
            let card_w = 320.0_f32.min(cw - 40.0);
            let card_h = 148.0_f32;
            let bx = cx + (cw - card_w) * 0.5;
            let by = cy + (ch - card_h) * 0.5;
            fill_rounded_rect(
                pixmap,
                bx * s,
                by * s,
                card_w * s,
                card_h * s,
                16.0 * s,
                pal.panel,
            );
            stroke_rounded_rect(
                pixmap,
                bx * s,
                by * s,
                card_w * s,
                card_h * s,
                16.0 * s,
                pal.line,
                1.0 * s,
            );
            draw_mini_kalab_mark(
                pixmap,
                (bx + card_w * 0.5 - 18.0) * s,
                (by + 24.0) * s,
                36.0 * s,
                pal,
            );
            self.text.draw_center(
                pixmap,
                "Open a photo to begin editing",
                (bx + card_w * 0.5) * s,
                (by + 88.0) * s,
                FontWeight::SemiBold,
                13.5 * s,
                pal.text,
            );
            self.text.draw_center(
                pixmap,
                "Click anywhere or press Ctrl+O · JPEG, PNG, WebP",
                (bx + card_w * 0.5) * s,
                (by + 112.0) * s,
                FontWeight::Regular,
                11.0 * s,
                pal.muted,
            );
            return;
        };

        let placed =
            state
                .viewport
                .placed_rect(cx, cy, cw, ch, edited.width as f32, edited.height as f32);
        state.last_image_rect = (placed.x, placed.y, placed.w, placed.h);

        // Subtle drop shadow + hairline frame behind image.
        fill_rect(
            pixmap,
            (placed.x - 1.0) * s,
            (placed.y - 1.0) * s,
            (placed.w + 2.0) * s,
            (placed.h + 2.0) * s,
            pal.line,
        );

        let split_x_phys = state
            .split_wipe
            .map(|t| ((placed.x + placed.w * t) * s).round() as i32);

        blit_frame(
            pixmap,
            edited,
            state.original_preview.as_ref(),
            split_x_phys,
            placed.x * s,
            placed.y * s,
            placed.w * s,
            placed.h * s,
            cx * s,
            cy * s,
            (cx + cw) * s,
            (cy + ch) * s,
        );

        // Split-screen Before/After wipe overlay (`Y`).
        if let Some(t) = state.split_wipe {
            let div_x = placed.x + placed.w * t;
            fill_rect(
                pixmap,
                (div_x - 0.75) * s,
                placed.y * s,
                1.5 * s,
                placed.h * s,
                Rgba8::rgb(0xFF, 0xFF, 0xFF),
            );
            let puck_y = placed.y + placed.h * 0.5;
            fill_circle(pixmap, div_x * s, puck_y * s, 12.0 * s, pal.panel);
            stroke_circle(pixmap, div_x * s, puck_y * s, 12.0 * s, pal.lit, 1.5 * s);
            fill_circle(pixmap, div_x * s, puck_y * s, 2.5 * s, pal.red);

            // Micro pills: BEFORE / AFTER.
            draw_canvas_badge(
                &mut self.text,
                pixmap,
                s,
                pal,
                placed.x + 12.0,
                placed.y + 12.0,
                "BEFORE",
                false,
            );
            draw_canvas_badge(
                &mut self.text,
                pixmap,
                s,
                pal,
                placed.x + placed.w - 64.0,
                placed.y + 12.0,
                "AFTER",
                true,
            );

            state.hit_regions.push(HitRegion {
                x: div_x - 14.0,
                y: placed.y,
                w: 28.0,
                h: placed.h,
                target: HitTarget::SplitDivider,
            });
        } else if state.show_before {
            draw_canvas_badge(
                &mut self.text,
                pixmap,
                s,
                pal,
                placed.x + 12.0,
                placed.y + 12.0,
                "ORIGINAL",
                false,
            );
        }

        // Crop overlay (`C` mode): darkened outside scrim + crisp white frame + rule-of-thirds grid.
        if state.active_tool == ToolCategory::Crop {
            let crop = state.recipe.geometry.crop.clamped();
            let rx = placed.x + crop.x * placed.w;
            let ry = placed.y + crop.y * placed.h;
            let rw = crop.w * placed.w;
            let rh = crop.h * placed.h;
            let scrim = Rgba8::rgba(0, 0, 0, 140);

            // 4 scrim bands around the crop rectangle.
            fill_rect(
                pixmap,
                placed.x * s,
                placed.y * s,
                placed.w * s,
                (ry - placed.y).max(0.0) * s,
                scrim,
            );
            fill_rect(
                pixmap,
                placed.x * s,
                (ry + rh) * s,
                placed.w * s,
                (placed.y + placed.h - (ry + rh)).max(0.0) * s,
                scrim,
            );
            fill_rect(
                pixmap,
                placed.x * s,
                ry * s,
                (rx - placed.x).max(0.0) * s,
                rh * s,
                scrim,
            );
            fill_rect(
                pixmap,
                (rx + rw) * s,
                ry * s,
                (placed.x + placed.w - (rx + rw)).max(0.0) * s,
                rh * s,
                scrim,
            );

            // Rule-of-thirds hairlines.
            let grid = Rgba8::rgba(255, 255, 255, 110);
            for i in 1..=2 {
                let f = i as f32 / 3.0;
                fill_rect(pixmap, (rx + rw * f) * s, ry * s, 1.0 * s, rh * s, grid);
                fill_rect(pixmap, rx * s, (ry + rh * f) * s, rw * s, 1.0 * s, grid);
            }

            // Crisp crop border & corner accents.
            stroke_rounded_rect(
                pixmap,
                rx * s,
                ry * s,
                rw * s,
                rh * s,
                1.0,
                Rgba8::rgb(255, 255, 255),
                1.5 * s,
            );
            let corner = 16.0_f32.min(rw * 0.3).min(rh * 0.3);
            let thick = 3.0 * s;
            for (cx0, cy0, dx, dy) in [
                (rx, ry, 1.0, 1.0),
                (rx + rw, ry, -1.0, 1.0),
                (rx, ry + rh, 1.0, -1.0),
                (rx + rw, ry + rh, -1.0, -1.0),
            ] {
                let hx = if dx > 0.0 { cx0 } else { cx0 - corner };
                let hy = if dy > 0.0 { cy0 } else { cy0 - 3.0 };
                fill_rect(
                    pixmap,
                    hx * s,
                    hy * s,
                    corner * s,
                    thick,
                    Rgba8::rgb(255, 255, 255),
                );
                let vx = if dx > 0.0 { cx0 } else { cx0 - 3.0 };
                let vy = if dy > 0.0 { cy0 } else { cy0 - corner };
                fill_rect(
                    pixmap,
                    vx * s,
                    vy * s,
                    thick,
                    corner * s,
                    Rgba8::rgb(255, 255, 255),
                );
            }
        }
    }

    fn draw_inspector(
        &mut self,
        pixmap: &mut PixmapMut<'_>,
        s: f32,
        pal: &Palette,
        state: &mut DarkroomState,
        rect: crate::Rect,
    ) {
        let x = rect.x as f32;
        let y = rect.y as f32;
        let w = rect.w as f32;
        let h = rect.h as f32;

        fill_rect(pixmap, x * s, y * s, w * s, h * s, pal.panel);
        fill_rect(pixmap, x * s, y * s, 1.0 * s, h * s, pal.line);

        let pad = 14.0;
        let inner_x = x + pad;
        let inner_w = w - pad * 2.0;
        let mut cy = y + 12.0;

        // 1. Live RGB Histogram card.
        let hist_h = 84.0;
        let hist_ref = state.preview.as_ref().map(|f| &f.histogram);
        draw_histogram_card(
            pixmap,
            s,
            pal,
            inner_x,
            cy,
            inner_w,
            hist_h,
            hist_ref,
            state.show_clipping,
        );
        state.hit_regions.push(HitRegion {
            x: inner_x,
            y: cy,
            w: inner_w,
            h: hist_h,
            target: HitTarget::HistogramToggleClip,
        });
        cy += hist_h + 14.0;

        // Hairline separator.
        fill_rect(pixmap, inner_x * s, cy * s, inner_w * s, 1.0 * s, pal.line);
        cy += 14.0;

        // 2. Section header + Reset button.
        let panel_title = match state.active_tool {
            ToolCategory::Auto => "AUTO",
            ToolCategory::Crop => "CROP & GEOMETRY",
            ToolCategory::Light => match state.light_subtab {
                LightSubTab::Basic => "LIGHT",
                LightSubTab::Curve => "TONE CURVE",
            },
            ToolCategory::Color => match state.color_subtab {
                ColorSubTab::Mix => "COLOR & HSL MIXER",
                ColorSubTab::Grading => "COLOR GRADING",
            },
            ToolCategory::Lut => "3D LUT PROFILES",
            ToolCategory::Effects => "EFFECTS",
            ToolCategory::Detail => "DETAIL",
            ToolCategory::Optics => "OPTICS",
            ToolCategory::Masking => "MASKING",
            ToolCategory::Heal => "HEALING",
            ToolCategory::Presets => "PRESETS",
            ToolCategory::Versions => "VERSIONS",
        };
        // Signature thin red accent bar next to active panel heading.
        fill_rounded_rect(
            pixmap,
            inner_x * s,
            (cy - 1.0) * s,
            3.0 * s,
            13.0 * s,
            1.5 * s,
            pal.red,
        );
        self.text.draw(
            pixmap,
            panel_title,
            (inner_x + 9.0) * s,
            (cy + 10.0) * s,
            FontWeight::SemiBold,
            11.0 * s,
            pal.text,
        );

        if matches!(
            state.active_tool,
            ToolCategory::Light
                | ToolCategory::Color
                | ToolCategory::Lut
                | ToolCategory::Effects
                | ToolCategory::Crop
        ) {
            let rst_w = 46.0;
            let rst_x = inner_x + inner_w - rst_w;
            let hov = state.hovered == Some(HitTarget::ResetActivePanel);
            if hov {
                fill_rounded_rect(
                    pixmap,
                    rst_x * s,
                    (cy - 4.0) * s,
                    rst_w * s,
                    20.0 * s,
                    6.0 * s,
                    pal.surface_2,
                );
            }
            self.text.draw_center(
                pixmap,
                "Reset",
                (rst_x + rst_w * 0.5) * s,
                (cy + 9.5) * s,
                FontWeight::Medium,
                10.5 * s,
                if hov { pal.text } else { pal.muted },
            );
            state.hit_regions.push(HitRegion {
                x: rst_x,
                y: cy - 4.0,
                w: rst_w,
                h: 20.0,
                target: HitTarget::ResetActivePanel,
            });
        }

        cy += 22.0;

        // 3. Panel content by active tool category.
        match state.active_tool {
            ToolCategory::Light => {
                // Sub-tab switcher: Basic | Tone Curve.
                let seg_w = (inner_w - 6.0) * 0.5;
                for (i, (label, tab, modified)) in [
                    (
                        "Basic",
                        LightSubTab::Basic,
                        state.recipe.light != kalab_core::recipe::LightParams::default(),
                    ),
                    (
                        "Tone Curve",
                        LightSubTab::Curve,
                        !state.recipe.curves.is_identity(),
                    ),
                ]
                .iter()
                .enumerate()
                {
                    let bx = inner_x + i as f32 * (seg_w + 6.0);
                    let active = state.light_subtab == *tab;
                    fill_rounded_rect(
                        pixmap,
                        bx * s,
                        cy * s,
                        seg_w * s,
                        26.0 * s,
                        8.0 * s,
                        if active { pal.lit } else { pal.surface },
                    );
                    self.text.draw_center(
                        pixmap,
                        label,
                        (bx + seg_w * 0.5) * s,
                        (cy + 17.0) * s,
                        FontWeight::Medium,
                        11.0 * s,
                        if active { pal.on_lit } else { pal.text },
                    );
                    if *modified {
                        fill_circle(
                            pixmap,
                            (bx + seg_w - 9.0) * s,
                            (cy + 13.0) * s,
                            2.2 * s,
                            pal.red,
                        );
                    }
                    state.hit_regions.push(HitRegion {
                        x: bx,
                        y: cy,
                        w: seg_w,
                        h: 26.0,
                        target: HitTarget::LightSubTab(*tab),
                    });
                }
                cy += 36.0;

                match state.light_subtab {
                    LightSubTab::Basic => {
                        for id in SliderId::LIGHT_SLIDERS {
                            self.draw_slider(pixmap, s, pal, state, id, inner_x, cy, inner_w);
                            cy += 41.0;
                        }
                    }
                    LightSubTab::Curve => {
                        self.draw_tone_curve_panel(pixmap, s, pal, state, inner_x, cy, inner_w);
                    }
                }
            }
            ToolCategory::Color => {
                // Sub-tab switcher: Mix (HSL) | Grading.
                let seg_w = (inner_w - 6.0) * 0.5;
                for (i, (label, tab, modified)) in [
                    (
                        "Mix (HSL)",
                        ColorSubTab::Mix,
                        state.recipe.color != kalab_core::recipe::ColorParams::default()
                            || !state.recipe.hsl.is_identity(),
                    ),
                    (
                        "Grading",
                        ColorSubTab::Grading,
                        !state.recipe.grading.is_identity(),
                    ),
                ]
                .iter()
                .enumerate()
                {
                    let bx = inner_x + i as f32 * (seg_w + 6.0);
                    let active = state.color_subtab == *tab;
                    fill_rounded_rect(
                        pixmap,
                        bx * s,
                        cy * s,
                        seg_w * s,
                        26.0 * s,
                        8.0 * s,
                        if active { pal.lit } else { pal.surface },
                    );
                    self.text.draw_center(
                        pixmap,
                        label,
                        (bx + seg_w * 0.5) * s,
                        (cy + 17.0) * s,
                        FontWeight::Medium,
                        11.0 * s,
                        if active { pal.on_lit } else { pal.text },
                    );
                    if *modified {
                        fill_circle(
                            pixmap,
                            (bx + seg_w - 9.0) * s,
                            (cy + 13.0) * s,
                            2.2 * s,
                            pal.red,
                        );
                    }
                    state.hit_regions.push(HitRegion {
                        x: bx,
                        y: cy,
                        w: seg_w,
                        h: 26.0,
                        target: HitTarget::ColorSubTab(*tab),
                    });
                }
                cy += 36.0;

                match state.color_subtab {
                    ColorSubTab::Mix => {
                        for id in SliderId::COLOR_SLIDERS {
                            self.draw_slider(pixmap, s, pal, state, id, inner_x, cy, inner_w);
                            cy += 36.0;
                        }
                        cy += 4.0;
                        fill_rect(pixmap, inner_x * s, cy * s, inner_w * s, 1.0 * s, pal.line);
                        cy += 12.0;

                        // HSL Color Mixer sub-header + B&W toggle pill.
                        self.text.draw(
                            pixmap,
                            "COLOR MIXER (HSL)",
                            inner_x * s,
                            (cy + 9.0) * s,
                            FontWeight::SemiBold,
                            10.0 * s,
                            pal.muted,
                        );
                        let bw_w = 44.0;
                        let bw_x = inner_x + inner_w - bw_w;
                        let bw_on = state.recipe.hsl.bw_mix;
                        fill_rounded_rect(
                            pixmap,
                            bw_x * s,
                            (cy - 4.0) * s,
                            bw_w * s,
                            20.0 * s,
                            10.0 * s,
                            if bw_on { pal.lit } else { pal.surface },
                        );
                        self.text.draw_center(
                            pixmap,
                            "B&W",
                            (bw_x + bw_w * 0.5) * s,
                            (cy + 9.5) * s,
                            FontWeight::SemiBold,
                            10.0 * s,
                            if bw_on { pal.on_lit } else { pal.muted },
                        );
                        state.hit_regions.push(HitRegion {
                            x: bw_x,
                            y: cy - 4.0,
                            w: bw_w,
                            h: 20.0,
                            target: HitTarget::HslBwToggle,
                        });
                        cy += 22.0;

                        // 8 circular color band swatches.
                        let step = inner_w / 8.0;
                        for (i, ch) in HslChannel::ALL.iter().enumerate() {
                            let sx = inner_x + (i as f32 + 0.5) * step;
                            let sy = cy + 11.0;
                            let [r, g, b] = ch.swatch_rgb();
                            let selected = state.selected_hsl == *ch;
                            let band = state.recipe.hsl.bands[ch.index()];
                            let modified =
                                band.hue != 0.0 || band.saturation != 0.0 || band.luminance != 0.0;

                            if selected {
                                stroke_circle(pixmap, sx * s, sy * s, 11.0 * s, pal.lit, 1.8 * s);
                            }
                            fill_circle(pixmap, sx * s, sy * s, 7.5 * s, Rgba8::rgb(r, g, b));
                            if modified {
                                fill_circle(pixmap, sx * s, (sy + 14.0) * s, 2.0 * s, pal.red);
                            }
                            state.hit_regions.push(HitRegion {
                                x: sx - step * 0.5,
                                y: cy,
                                w: step,
                                h: 28.0,
                                target: HitTarget::HslChannel(*ch),
                            });
                        }
                        cy += 38.0;

                        // Active channel name + Hue/Sat/Lum sliders.
                        let ch = state.selected_hsl;
                        self.text.draw(
                            pixmap,
                            ch.label(),
                            inner_x * s,
                            (cy + 8.0) * s,
                            FontWeight::Medium,
                            11.0 * s,
                            pal.text,
                        );
                        cy += 16.0;
                        for id in SliderId::hsl_sliders(ch) {
                            self.draw_slider(pixmap, s, pal, state, id, inner_x, cy, inner_w);
                            cy += 36.0;
                        }
                    }
                    ColorSubTab::Grading => {
                        self.draw_color_grading_panel(pixmap, s, pal, state, inner_x, cy, inner_w);
                    }
                }
            }
            ToolCategory::Lut => {
                // Active LUT status card.
                let active_name = state
                    .recipe
                    .lut
                    .name
                    .as_deref()
                    .unwrap_or("None (Identity)");
                fill_rounded_rect(
                    pixmap,
                    inner_x * s,
                    cy * s,
                    inner_w * s,
                    44.0 * s,
                    10.0 * s,
                    pal.surface,
                );
                stroke_rounded_rect(
                    pixmap,
                    inner_x * s,
                    cy * s,
                    inner_w * s,
                    44.0 * s,
                    10.0 * s,
                    pal.line,
                    1.0 * s,
                );
                self.text.draw(
                    pixmap,
                    "ACTIVE 3D LUT",
                    (inner_x + 12.0) * s,
                    (cy + 15.0) * s,
                    FontWeight::Medium,
                    9.5 * s,
                    pal.muted,
                );
                self.text.draw(
                    pixmap,
                    active_name,
                    (inner_x + 12.0) * s,
                    (cy + 33.0) * s,
                    FontWeight::SemiBold,
                    12.0 * s,
                    pal.text,
                );
                cy += 56.0;

                // Placement segmented control (Profile vs Look).
                let seg_w = (inner_w - 6.0) * 0.5;
                for (i, (label, pl)) in [
                    ("Profile (Pre)", LutPlacement::Profile),
                    ("Look (Post)", LutPlacement::Look),
                ]
                .iter()
                .enumerate()
                {
                    let bx = inner_x + i as f32 * (seg_w + 6.0);
                    let active = state.recipe.lut.placement == *pl;
                    fill_rounded_rect(
                        pixmap,
                        bx * s,
                        cy * s,
                        seg_w * s,
                        28.0 * s,
                        8.0 * s,
                        if active { pal.lit } else { pal.surface },
                    );
                    self.text.draw_center(
                        pixmap,
                        label,
                        (bx + seg_w * 0.5) * s,
                        (cy + 18.0) * s,
                        FontWeight::Medium,
                        11.0 * s,
                        if active { pal.on_lit } else { pal.text },
                    );
                    state.hit_regions.push(HitRegion {
                        x: bx,
                        y: cy,
                        w: seg_w,
                        h: 28.0,
                        target: HitTarget::LutPlacement(*pl),
                    });
                }
                cy += 40.0;

                // Intensity slider (0..200%).
                self.draw_slider(
                    pixmap,
                    s,
                    pal,
                    state,
                    SliderId::LutIntensity,
                    inner_x,
                    cy,
                    inner_w,
                );
                cy += 46.0;

                // Built-in film LUTs grid + None.
                self.text.draw(
                    pixmap,
                    "BUILT-IN FILM PROFILES",
                    inner_x * s,
                    (cy + 9.0) * s,
                    FontWeight::SemiBold,
                    10.0 * s,
                    pal.muted,
                );
                cy += 18.0;

                let cell_w = (inner_w - 8.0) * 0.5;
                for (idx, kind) in BuiltinLut::ALL.iter().enumerate() {
                    let col = (idx % 2) as f32;
                    let row = (idx / 2) as f32;
                    let bx = inner_x + col * (cell_w + 8.0);
                    let by = cy + row * 38.0;
                    let active = state.recipe.lut.name.as_deref() == Some(kind.label());
                    let hov = state.hovered == Some(HitTarget::LutBuiltin(*kind));
                    fill_rounded_rect(
                        pixmap,
                        bx * s,
                        by * s,
                        cell_w * s,
                        30.0 * s,
                        8.0 * s,
                        if active {
                            pal.lit
                        } else if hov {
                            pal.surface_2
                        } else {
                            pal.surface
                        },
                    );
                    stroke_rounded_rect(
                        pixmap,
                        bx * s,
                        by * s,
                        cell_w * s,
                        30.0 * s,
                        8.0 * s,
                        if active { pal.lit } else { pal.line },
                        1.0 * s,
                    );
                    self.text.draw_center(
                        pixmap,
                        kind.label(),
                        (bx + cell_w * 0.5) * s,
                        (by + 19.0) * s,
                        FontWeight::Medium,
                        11.0 * s,
                        if active { pal.on_lit } else { pal.text },
                    );
                    state.hit_regions.push(HitRegion {
                        x: bx,
                        y: by,
                        w: cell_w,
                        h: 30.0,
                        target: HitTarget::LutBuiltin(*kind),
                    });
                }
                cy += 84.0;

                // Action buttons: Load .cube, Bake .cube, Clear LUT.
                self.draw_action_button(
                    pixmap,
                    s,
                    pal,
                    state,
                    inner_x,
                    cy,
                    inner_w,
                    32.0,
                    "Load .cube LUT...",
                    HitTarget::LutLoadCube,
                    false,
                );
                cy += 40.0;
                self.draw_action_button(
                    pixmap,
                    s,
                    pal,
                    state,
                    inner_x,
                    cy,
                    inner_w,
                    32.0,
                    "Export Edits as .cube LUT",
                    HitTarget::LutBakeCube,
                    false,
                );
                cy += 40.0;
                if state.active_lut.is_some() {
                    self.draw_action_button(
                        pixmap,
                        s,
                        pal,
                        state,
                        inner_x,
                        cy,
                        inner_w,
                        30.0,
                        "Clear Active LUT",
                        HitTarget::LutNone,
                        true,
                    );
                }
            }
            ToolCategory::Effects => {
                self.text.draw(
                    pixmap,
                    "POST-CROP VIGNETTE",
                    inner_x * s,
                    (cy + 8.0) * s,
                    FontWeight::SemiBold,
                    10.0 * s,
                    pal.muted,
                );
                cy += 16.0;
                for id in SliderId::VIGNETTE_SLIDERS {
                    self.draw_slider(pixmap, s, pal, state, id, inner_x, cy, inner_w);
                    cy += 36.0;
                }
                cy += 6.0;
                fill_rect(pixmap, inner_x * s, cy * s, inner_w * s, 1.0 * s, pal.line);
                cy += 12.0;

                self.text.draw(
                    pixmap,
                    "FILM GRAIN",
                    inner_x * s,
                    (cy + 8.0) * s,
                    FontWeight::SemiBold,
                    10.0 * s,
                    pal.muted,
                );
                cy += 16.0;
                for id in SliderId::GRAIN_SLIDERS {
                    self.draw_slider(pixmap, s, pal, state, id, inner_x, cy, inner_w);
                    cy += 36.0;
                }
            }
            ToolCategory::Presets => {
                self.draw_presets_panel(pixmap, s, pal, state, inner_x, cy, inner_w);
            }
            ToolCategory::Versions => {
                self.draw_versions_panel(pixmap, s, pal, state, inner_x, cy, inner_w);
            }
            ToolCategory::Crop => {
                // Aspect ratio preset chips (3x2 grid).
                self.text.draw(
                    pixmap,
                    "ASPECT RATIO",
                    inner_x * s,
                    (cy + 9.0) * s,
                    FontWeight::SemiBold,
                    10.0 * s,
                    pal.muted,
                );
                cy += 18.0;

                let cell_w = (inner_w - 12.0) / 3.0;
                for (i, preset) in AspectPreset::ALL.iter().enumerate() {
                    let col = (i % 3) as f32;
                    let row = (i / 3) as f32;
                    let bx = inner_x + col * (cell_w + 6.0);
                    let by = cy + row * 34.0;
                    let active = state.recipe.geometry.aspect_preset == *preset;
                    fill_rounded_rect(
                        pixmap,
                        bx * s,
                        by * s,
                        cell_w * s,
                        28.0 * s,
                        8.0 * s,
                        if active { pal.lit } else { pal.surface },
                    );
                    self.text.draw_center(
                        pixmap,
                        preset.label(),
                        (bx + cell_w * 0.5) * s,
                        (by + 18.0) * s,
                        FontWeight::Medium,
                        11.0 * s,
                        if active { pal.on_lit } else { pal.text },
                    );
                    state.hit_regions.push(HitRegion {
                        x: bx,
                        y: by,
                        w: cell_w,
                        h: 28.0,
                        target: HitTarget::AspectPreset(*preset),
                    });
                }
                cy += 78.0;

                // Straighten slider.
                self.draw_slider(
                    pixmap,
                    s,
                    pal,
                    state,
                    SliderId::Straighten,
                    inner_x,
                    cy,
                    inner_w,
                );
                cy += 46.0;

                // Rotate & Flip button row.
                let bw = (inner_w - 18.0) / 4.0;
                for (i, (icon, target)) in [
                    (Icon::RotateCcw, HitTarget::RotateCcw),
                    (Icon::RotateCw, HitTarget::RotateCw),
                    (Icon::FlipH, HitTarget::FlipH),
                    (Icon::FlipV, HitTarget::FlipV),
                ]
                .iter()
                .enumerate()
                {
                    let bx = inner_x + i as f32 * (bw + 6.0);
                    let hov = state.hovered == Some(*target);
                    fill_rounded_rect(
                        pixmap,
                        bx * s,
                        cy * s,
                        bw * s,
                        32.0 * s,
                        8.0 * s,
                        if hov { pal.surface_2 } else { pal.surface },
                    );
                    stroke_rounded_rect(
                        pixmap,
                        bx * s,
                        cy * s,
                        bw * s,
                        32.0 * s,
                        8.0 * s,
                        pal.line,
                        1.0 * s,
                    );
                    draw_icon(
                        pixmap,
                        *icon,
                        (bx + (bw - 16.0) * 0.5) * s,
                        (cy + 8.0) * s,
                        16.0 * s,
                        pal.text,
                        1.75,
                    );
                    state.hit_regions.push(HitRegion {
                        x: bx,
                        y: cy,
                        w: bw,
                        h: 32.0,
                        target: *target,
                    });
                }
                cy += 44.0;
                self.draw_action_button(
                    pixmap,
                    s,
                    pal,
                    state,
                    inner_x,
                    cy,
                    inner_w,
                    30.0,
                    "Reset Crop & Rotation",
                    HitTarget::ResetCrop,
                    false,
                );
            }
            ToolCategory::Auto => {
                self.text.draw(
                    pixmap,
                    "Instant percentile tonal & color balance.",
                    inner_x * s,
                    (cy + 10.0) * s,
                    FontWeight::Regular,
                    11.5 * s,
                    pal.muted,
                );
                cy += 26.0;
                self.draw_action_button(
                    pixmap,
                    s,
                    pal,
                    state,
                    inner_x,
                    cy,
                    inner_w,
                    34.0,
                    "Auto Tone & Exposure",
                    HitTarget::AutoTone,
                    false,
                );
                cy += 42.0;
                self.draw_action_button(
                    pixmap,
                    s,
                    pal,
                    state,
                    inner_x,
                    cy,
                    inner_w,
                    34.0,
                    "Auto White Balance",
                    HitTarget::AutoWb,
                    false,
                );
            }
            other => {
                let milestone = match other {
                    ToolCategory::Detail => "M3 · Sharpening (Edge Mask) & Noise Reduction",
                    ToolCategory::Optics => "M4 · Chromatic Aberration & Lens Distortion",
                    ToolCategory::Masking => "M4 · Linear, Radial, Brush & Range Masks",
                    ToolCategory::Heal => "M5 · Non-destructive Heal & Clone Brush",
                    _ => "",
                };
                fill_rounded_rect(
                    pixmap,
                    inner_x * s,
                    cy * s,
                    inner_w * s,
                    82.0 * s,
                    12.0 * s,
                    pal.surface,
                );
                stroke_rounded_rect(
                    pixmap,
                    inner_x * s,
                    cy * s,
                    inner_w * s,
                    82.0 * s,
                    12.0 * s,
                    pal.line,
                    1.0 * s,
                );
                self.text.draw(
                    pixmap,
                    "Scheduled on Roadmap",
                    (inner_x + 14.0) * s,
                    (cy + 28.0) * s,
                    FontWeight::SemiBold,
                    12.0 * s,
                    pal.text,
                );
                self.text.draw(
                    pixmap,
                    milestone,
                    (inner_x + 14.0) * s,
                    (cy + 50.0) * s,
                    FontWeight::Regular,
                    10.5 * s,
                    pal.muted,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_tone_curve_panel(
        &mut self,
        pixmap: &mut PixmapMut<'_>,
        s: f32,
        pal: &Palette,
        state: &mut DarkroomState,
        x: f32,
        mut cy: f32,
        w: f32,
    ) {
        // 5-pill channel mode selector: Param | RGB | R | G | B.
        let modes: [(&str, CurveMode, Option<Rgba8>, bool); 5] = [
            (
                "Param",
                CurveMode::Parametric,
                None,
                !state.recipe.curves.parametric.is_identity(),
            ),
            (
                "RGB",
                CurveMode::Point(CurveChannel::Master),
                None,
                !kalab_core::curve::ToneCurveParams::is_channel_identity(
                    &state.recipe.curves.master,
                ),
            ),
            (
                "R",
                CurveMode::Point(CurveChannel::Red),
                Some(Rgba8::rgb(0xE8, 0x45, 0x45)),
                !kalab_core::curve::ToneCurveParams::is_channel_identity(&state.recipe.curves.red),
            ),
            (
                "G",
                CurveMode::Point(CurveChannel::Green),
                Some(Rgba8::rgb(0x4E, 0xC2, 0x6E)),
                !kalab_core::curve::ToneCurveParams::is_channel_identity(
                    &state.recipe.curves.green,
                ),
            ),
            (
                "B",
                CurveMode::Point(CurveChannel::Blue),
                Some(Rgba8::rgb(0x4D, 0x8E, 0xF0)),
                !kalab_core::curve::ToneCurveParams::is_channel_identity(&state.recipe.curves.blue),
            ),
        ];
        let gap = 4.0;
        let pw = (w - gap * 4.0) / 5.0;
        for (i, (label, mode, dot_col, modified)) in modes.iter().enumerate() {
            let bx = x + i as f32 * (pw + gap);
            let active = state.curve_mode == *mode;
            fill_rounded_rect(
                pixmap,
                bx * s,
                cy * s,
                pw * s,
                24.0 * s,
                7.0 * s,
                if active { pal.lit } else { pal.surface },
            );
            let fg = if active {
                pal.on_lit
            } else if let Some(dc) = dot_col {
                *dc
            } else {
                pal.text
            };
            self.text.draw_center(
                pixmap,
                label,
                (bx + pw * 0.5) * s,
                (cy + 16.0) * s,
                FontWeight::SemiBold,
                10.5 * s,
                fg,
            );
            if *modified {
                fill_circle(
                    pixmap,
                    (bx + pw - 5.5) * s,
                    (cy + 5.5) * s,
                    2.0 * s,
                    pal.red,
                );
            }
            state.hit_regions.push(HitRegion {
                x: bx,
                y: cy,
                w: pw,
                h: 24.0,
                target: HitTarget::CurveMode(*mode),
            });
        }
        cy += 32.0;

        // Interactive Tone Curve graph card (w x 192 px).
        let graph_h = 192.0;
        fill_rounded_rect(
            pixmap,
            x * s,
            cy * s,
            w * s,
            graph_h * s,
            10.0 * s,
            pal.surface,
        );
        stroke_rounded_rect(
            pixmap,
            x * s,
            cy * s,
            w * s,
            graph_h * s,
            10.0 * s,
            pal.line,
            1.0 * s,
        );

        let pad = 10.0;
        let gx = x + pad;
        let gy = cy + pad;
        let gw = w - pad * 2.0;
        let gh = graph_h - pad * 2.0;

        // Subtle 4x4 tonal grid + identity diagonal.
        for i in 1..4 {
            let f = i as f32 / 4.0;
            fill_rect(pixmap, (gx + gw * f) * s, gy * s, 1.0 * s, gh * s, pal.line);
            fill_rect(pixmap, gx * s, (gy + gh * f) * s, gw * s, 1.0 * s, pal.line);
        }
        draw_line(
            pixmap,
            gx * s,
            (gy + gh) * s,
            (gx + gw) * s,
            gy * s,
            pal.line_strong,
            1.0 * s,
        );

        // Soft live histogram backdrop inside the curve graph.
        if let Some(ref frame) = state.preview {
            let hist = &frame.histogram;
            let peak = hist.peak_interior().max(1) as f32;
            let mut pb = PathBuilder::new();
            pb.move_to(gx * s, (gy + gh) * s);
            for i in 0..64 {
                let b = i * 4;
                let lum = ((hist.r[b] + hist.g[b] + hist.b[b]) as f32 / 3.0) / peak;
                let px = (gx + (i as f32 / 63.0) * gw) * s;
                let py = (gy + gh - lum.min(1.0) * gh * 0.72) * s;
                pb.line_to(px, py);
            }
            pb.line_to((gx + gw) * s, (gy + gh) * s);
            pb.close();
            if let Some(path) = pb.finish() {
                let mut paint = Paint::default();
                paint.set_color(to_color(Rgba8::rgba(
                    pal.muted.r,
                    pal.muted.g,
                    pal.muted.b,
                    38,
                )));
                paint.anti_alias = true;
                pixmap.fill_path(
                    &path,
                    &paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }

        // Faint ghost curves for inactive modified RGB channels.
        for (ch, col) in [
            (CurveChannel::Red, Rgba8::rgba(0xE8, 0x45, 0x45, 95)),
            (CurveChannel::Green, Rgba8::rgba(0x4E, 0xC2, 0x6E, 95)),
            (CurveChannel::Blue, Rgba8::rgba(0x4D, 0x8E, 0xF0, 95)),
        ] {
            if state.curve_mode != CurveMode::Point(ch)
                && !kalab_core::curve::ToneCurveParams::is_channel_identity(
                    state.recipe.curves.points(ch),
                )
            {
                let sp = MonotoneSpline::new(state.recipe.curves.points(ch));
                draw_sampled_curve(pixmap, s, gx, gy, gw, gh, col, 1.3, |t| sp.eval(t));
            }
        }

        // Active curve stroke + control points.
        match state.curve_mode {
            CurveMode::Parametric => {
                let param = state.recipe.curves.parametric;
                draw_sampled_curve(pixmap, s, gx, gy, gw, gh, pal.lit, 2.0, |t| param.eval(t));
            }
            CurveMode::Point(ch) => {
                let stroke_col = match ch {
                    CurveChannel::Master => pal.lit,
                    CurveChannel::Red => Rgba8::rgb(0xE8, 0x45, 0x45),
                    CurveChannel::Green => Rgba8::rgb(0x4E, 0xC2, 0x6E),
                    CurveChannel::Blue => Rgba8::rgb(0x4D, 0x8E, 0xF0),
                };
                let sp = MonotoneSpline::new(state.recipe.curves.points(ch));
                draw_sampled_curve(pixmap, s, gx, gy, gw, gh, stroke_col, 2.0, |t| sp.eval(t));
                for (idx, pt) in state.recipe.curves.points(ch).iter().enumerate() {
                    let px = gx + pt.x * gw;
                    let py = gy + (1.0 - pt.y) * gh;
                    let sel = state.selected_curve_pt == Some(idx);
                    let r = if sel { 5.5 } else { 4.5 };
                    fill_circle(pixmap, px * s, py * s, r * s, pal.panel);
                    stroke_circle(
                        pixmap,
                        px * s,
                        py * s,
                        r * s,
                        if sel { pal.red } else { stroke_col },
                        1.8 * s,
                    );
                }
            }
        }

        state.hit_regions.push(HitRegion {
            x,
            y: cy,
            w,
            h: graph_h,
            target: HitTarget::CurveCanvas,
        });
        cy += graph_h + 10.0;

        // Controls beneath the curve graph.
        match state.curve_mode {
            CurveMode::Parametric => {
                for id in SliderId::CURVE_PARAM_SLIDERS {
                    self.draw_slider(pixmap, s, pal, state, id, x, cy, w);
                    cy += 36.0;
                }
            }
            CurveMode::Point(_) => {
                self.text.draw(
                    pixmap,
                    "Click to add · Drag to shape · Right/2× click removes",
                    x * s,
                    (cy + 10.0) * s,
                    FontWeight::Regular,
                    9.8 * s,
                    pal.muted,
                );
                cy += 22.0;

                self.text.draw(
                    pixmap,
                    "CURVE PRESETS",
                    x * s,
                    (cy + 8.0) * s,
                    FontWeight::SemiBold,
                    9.8 * s,
                    pal.muted,
                );
                cy += 16.0;

                let cw = (w - 8.0) * 0.5;
                for (i, preset) in CurvePreset::ALL.iter().enumerate() {
                    let col = (i % 2) as f32;
                    let row = (i / 2) as f32;
                    let bx = x + col * (cw + 8.0);
                    let by = cy + row * 34.0;
                    let hov = state.hovered == Some(HitTarget::CurvePreset(*preset));
                    fill_rounded_rect(
                        pixmap,
                        bx * s,
                        by * s,
                        cw * s,
                        28.0 * s,
                        8.0 * s,
                        if hov { pal.surface_2 } else { pal.surface },
                    );
                    stroke_rounded_rect(
                        pixmap,
                        bx * s,
                        by * s,
                        cw * s,
                        28.0 * s,
                        8.0 * s,
                        pal.line,
                        1.0 * s,
                    );
                    self.text.draw_center(
                        pixmap,
                        preset.label(),
                        (bx + cw * 0.5) * s,
                        (by + 18.0) * s,
                        FontWeight::Medium,
                        11.0 * s,
                        pal.text,
                    );
                    state.hit_regions.push(HitRegion {
                        x: bx,
                        y: by,
                        w: cw,
                        h: 28.0,
                        target: HitTarget::CurvePreset(*preset),
                    });
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_color_grading_panel(
        &mut self,
        pixmap: &mut PixmapMut<'_>,
        s: f32,
        pal: &Palette,
        state: &mut DarkroomState,
        x: f32,
        mut cy: f32,
        w: f32,
    ) {
        // 5-pill view switcher: 3-Way | Shad | Mid | High | Glob.
        let tabs: [(&str, GradingViewMode, bool); 5] = [
            (
                "3-Way",
                GradingViewMode::ThreeWay,
                !state.recipe.grading.shadows.is_identity()
                    || !state.recipe.grading.midtones.is_identity()
                    || !state.recipe.grading.highlights.is_identity(),
            ),
            (
                "Shad",
                GradingViewMode::Single(GradingWheelKind::Shadows),
                !state.recipe.grading.shadows.is_identity(),
            ),
            (
                "Mid",
                GradingViewMode::Single(GradingWheelKind::Midtones),
                !state.recipe.grading.midtones.is_identity(),
            ),
            (
                "High",
                GradingViewMode::Single(GradingWheelKind::Highlights),
                !state.recipe.grading.highlights.is_identity(),
            ),
            (
                "Glob",
                GradingViewMode::Single(GradingWheelKind::Global),
                !state.recipe.grading.global.is_identity(),
            ),
        ];
        let gap = 4.0;
        let pw = (w - gap * 4.0) / 5.0;
        for (i, (label, mode, modified)) in tabs.iter().enumerate() {
            let bx = x + i as f32 * (pw + gap);
            let active = state.grading_view == *mode;
            fill_rounded_rect(
                pixmap,
                bx * s,
                cy * s,
                pw * s,
                24.0 * s,
                7.0 * s,
                if active { pal.lit } else { pal.surface },
            );
            self.text.draw_center(
                pixmap,
                label,
                (bx + pw * 0.5) * s,
                (cy + 16.0) * s,
                FontWeight::SemiBold,
                10.0 * s,
                if active { pal.on_lit } else { pal.text },
            );
            if *modified {
                fill_circle(
                    pixmap,
                    (bx + pw - 5.5) * s,
                    (cy + 5.5) * s,
                    2.0 * s,
                    pal.red,
                );
            }
            state.hit_regions.push(HitRegion {
                x: bx,
                y: cy,
                w: pw,
                h: 24.0,
                target: HitTarget::GradingView(*mode),
            });
        }
        cy += 34.0;

        // Render either the Lightroom 3-Way Triangle or a Large Precision Single Wheel.
        match state.grading_view {
            GradingViewMode::ThreeWay => {
                let r = 44.0_f32;
                let top_cx = x + w * 0.5;
                let top_cy = cy + r + 14.0;
                let bot_y = top_cy + r * 2.0 + 24.0;
                let left_cx = x + w * 0.25;
                let right_cx = x + w * 0.75;

                for (kind, cx, wy) in [
                    (GradingWheelKind::Midtones, top_cx, top_cy),
                    (GradingWheelKind::Shadows, left_cx, bot_y),
                    (GradingWheelKind::Highlights, right_cx, bot_y),
                ] {
                    self.draw_single_grading_wheel(pixmap, s, pal, state, kind, cx, wy, r);
                }
                cy = bot_y + r + 24.0;
            }
            GradingViewMode::Single(kind) => {
                let r = 78.0_f32;
                let cx = x + w * 0.5;
                let wy = cy + r + 16.0;
                self.draw_single_grading_wheel(pixmap, s, pal, state, kind, cx, wy, r);
                cy = wy + r + 28.0;
            }
        }

        // Active wheel summary readout + Luminance / Blending / Balance sliders.
        let active_k = state.active_grading_wheel;
        let w_val = state.recipe.grading.wheel(active_k);
        let readout = format!(
            "{} · H {}° · S {}",
            active_k.label(),
            w_val.hue.round() as i32,
            w_val.sat.round() as i32
        );
        self.text.draw(
            pixmap,
            &readout,
            x * s,
            (cy + 8.0) * s,
            FontWeight::Medium,
            10.5 * s,
            pal.muted,
        );
        cy += 18.0;

        self.draw_slider(
            pixmap,
            s,
            pal,
            state,
            SliderId::GradingLum(active_k),
            x,
            cy,
            w,
        );
        cy += 38.0;
        self.draw_slider(pixmap, s, pal, state, SliderId::GradingBlending, x, cy, w);
        cy += 38.0;
        self.draw_slider(pixmap, s, pal, state, SliderId::GradingBalance, x, cy, w);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_single_grading_wheel(
        &mut self,
        pixmap: &mut PixmapMut<'_>,
        s: f32,
        pal: &Palette,
        state: &mut DarkroomState,
        kind: GradingWheelKind,
        cx: f32,
        cy: f32,
        r: f32,
    ) {
        let wheel = state.recipe.grading.wheel(kind);
        let active = state.active_grading_wheel == kind;
        let modified = !wheel.is_identity();

        // Label centered above wheel.
        self.text.draw_center(
            pixmap,
            kind.label(),
            cx * s,
            (cy - r - 5.0) * s,
            if active {
                FontWeight::SemiBold
            } else {
                FontWeight::Medium
            },
            10.0 * s,
            if active { pal.text } else { pal.muted },
        );

        // Smooth procedural HSV wheel disc.
        draw_hsv_color_disc(pixmap, cx * s, cy * s, r * s, pal);

        // Outer hairline ring (lit if selected).
        stroke_circle(
            pixmap,
            cx * s,
            cy * s,
            r * s,
            if active { pal.lit } else { pal.line_strong },
            if active { 1.6 * s } else { 1.0 * s },
        );

        // Subtle center crosshair.
        fill_rect(
            pixmap,
            (cx - 4.0) * s,
            (cy - 0.5) * s,
            8.0 * s,
            1.0 * s,
            Rgba8::rgba(255, 255, 255, 110),
        );
        fill_rect(
            pixmap,
            (cx - 0.5) * s,
            (cy - 4.0) * s,
            1.0 * s,
            8.0 * s,
            Rgba8::rgba(255, 255, 255, 110),
        );

        // Draggable puck position from (hue, sat).
        let rad = wheel.hue.to_radians();
        let dist = (wheel.sat / 100.0).clamp(0.0, 1.0) * (r - 4.0);
        let px = cx + rad.cos() * dist;
        let py = cy - rad.sin() * dist;

        if dist > 2.0 {
            draw_line(
                pixmap,
                cx * s,
                cy * s,
                px * s,
                py * s,
                Rgba8::rgba(255, 255, 255, 150),
                1.1 * s,
            );
        }

        let tint_rgb = hsv_to_srgb(wheel.hue, (wheel.sat / 100.0).clamp(0.0, 1.0), 0.92);
        let puck_col = Rgba8::rgb(
            (tint_rgb[0] * 255.0) as u8,
            (tint_rgb[1] * 255.0) as u8,
            (tint_rgb[2] * 255.0) as u8,
        );
        fill_circle(pixmap, px * s, py * s, 5.5 * s, puck_col);
        stroke_circle(
            pixmap,
            px * s,
            py * s,
            5.5 * s,
            if active {
                pal.lit
            } else {
                Rgba8::rgb(255, 255, 255)
            },
            1.8 * s,
        );
        if modified {
            fill_circle(
                pixmap,
                (cx + r - 3.0) * s,
                (cy - r + 3.0) * s,
                2.2 * s,
                pal.red,
            );
        }

        state.hit_regions.push(HitRegion {
            x: cx - r,
            y: cy - r,
            w: r * 2.0,
            h: r * 2.0,
            target: HitTarget::GradingWheel(kind),
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_presets_panel(
        &mut self,
        pixmap: &mut PixmapMut<'_>,
        s: f32,
        pal: &Palette,
        state: &mut DarkroomState,
        x: f32,
        mut cy: f32,
        w: f32,
    ) {
        // 1. Copy / Paste Settings bar + selective CopyMask chips.
        self.text.draw(
            pixmap,
            "COPY / PASTE SETTINGS",
            x * s,
            (cy + 8.0) * s,
            FontWeight::SemiBold,
            9.8 * s,
            pal.muted,
        );
        cy += 16.0;

        let half_w = (w - 6.0) * 0.5;
        self.draw_action_button(
            pixmap,
            s,
            pal,
            state,
            x,
            cy,
            half_w,
            28.0,
            "Copy Settings",
            HitTarget::CopySettings,
            false,
        );
        let paste_label = if state.clipboard_recipe.is_some() {
            "Paste Settings"
        } else {
            "Paste (Empty)"
        };
        self.draw_action_button(
            pixmap,
            s,
            pal,
            state,
            x + half_w + 6.0,
            cy,
            half_w,
            28.0,
            paste_label,
            HitTarget::PasteSettings,
            false,
        );
        cy += 34.0;

        // Selective CopyMask 4x2 pill toggles.
        let chip_w = (w - 12.0) / 4.0;
        for (i, field) in CopyMaskField::ALL.iter().enumerate() {
            let col = (i % 4) as f32;
            let row = (i / 4) as f32;
            let bx = x + col * (chip_w + 4.0);
            let by = cy + row * 24.0;
            let on = field.get(state.copy_mask);
            fill_rounded_rect(
                pixmap,
                bx * s,
                by * s,
                chip_w * s,
                20.0 * s,
                6.0 * s,
                if on { pal.surface_2 } else { pal.surface },
            );
            stroke_rounded_rect(
                pixmap,
                bx * s,
                by * s,
                chip_w * s,
                20.0 * s,
                6.0 * s,
                if on { pal.line_strong } else { pal.line },
                1.0 * s,
            );
            if on {
                fill_circle(pixmap, (bx + 7.0) * s, (by + 10.0) * s, 2.0 * s, pal.red);
            }
            self.text.draw_center(
                pixmap,
                field.label(),
                (bx + chip_w * 0.5 + if on { 3.0 } else { 0.0 }) * s,
                (by + 13.5) * s,
                FontWeight::Medium,
                9.5 * s,
                if on { pal.text } else { pal.muted },
            );
            state.hit_regions.push(HitRegion {
                x: bx,
                y: by,
                w: chip_w,
                h: 20.0,
                target: HitTarget::CopyMaskToggle(*field),
            });
        }
        cy += 56.0;
        fill_rect(pixmap, x * s, cy * s, w * s, 1.0 * s, pal.line);
        cy += 12.0;

        // 2. Built-in Curated Presets (2-column grid).
        self.text.draw(
            pixmap,
            "STARTER PRESETS",
            x * s,
            (cy + 8.0) * s,
            FontWeight::SemiBold,
            9.8 * s,
            pal.muted,
        );
        cy += 16.0;

        let card_w = (w - 8.0) * 0.5;
        let card_h = 40.0;
        let builtins: Vec<(String, String, String, [u8; 3])> = state
            .builtin_presets
            .iter()
            .map(|p| {
                (
                    p.id.clone(),
                    p.name.clone(),
                    p.category.clone(),
                    p.swatch_rgb,
                )
            })
            .collect();
        for (i, (id, name, cat, sw)) in builtins.iter().enumerate() {
            let col = (i % 2) as f32;
            let row = (i / 2) as f32;
            let bx = x + col * (card_w + 8.0);
            let by = cy + row * (card_h + 6.0);
            let active = state.active_preset_id.as_deref() == Some(id.as_str());
            let hov = state.hovered == Some(HitTarget::ApplyBuiltinPreset(i));
            fill_rounded_rect(
                pixmap,
                bx * s,
                by * s,
                card_w * s,
                card_h * s,
                8.0 * s,
                if active || hov {
                    pal.surface_2
                } else {
                    pal.surface
                },
            );
            stroke_rounded_rect(
                pixmap,
                bx * s,
                by * s,
                card_w * s,
                card_h * s,
                8.0 * s,
                if active { pal.lit } else { pal.line },
                if active { 1.4 * s } else { 1.0 * s },
            );
            fill_circle(
                pixmap,
                (bx + 11.0) * s,
                (by + 15.0) * s,
                3.5 * s,
                Rgba8::rgb(sw[0], sw[1], sw[2]),
            );
            self.text.draw(
                pixmap,
                name,
                (bx + 20.0) * s,
                (by + 18.0) * s,
                FontWeight::SemiBold,
                10.5 * s,
                pal.text,
            );
            self.text.draw(
                pixmap,
                cat,
                (bx + 20.0) * s,
                (by + 32.0) * s,
                FontWeight::Regular,
                9.2 * s,
                pal.muted,
            );
            state.hit_regions.push(HitRegion {
                x: bx,
                y: by,
                w: card_w,
                h: card_h,
                target: HitTarget::ApplyBuiltinPreset(i),
            });
        }
        cy += 3.0 * (card_h + 6.0) + 8.0;

        // 3. Save Custom Preset + User Presets list.
        self.draw_action_button(
            pixmap,
            s,
            pal,
            state,
            x,
            cy,
            w,
            30.0,
            "+ Save Current Look as Preset",
            HitTarget::SaveUserPreset,
            false,
        );
        cy += 38.0;

        if !state.user_presets.is_empty() {
            self.text.draw(
                pixmap,
                "USER PRESETS",
                x * s,
                (cy + 8.0) * s,
                FontWeight::SemiBold,
                9.8 * s,
                pal.muted,
            );
            cy += 16.0;
            let user_items: Vec<(String, String)> = state
                .user_presets
                .iter()
                .take(4)
                .map(|p| (p.id.clone(), p.name.clone()))
                .collect();
            for (i, (id, name)) in user_items.iter().enumerate() {
                let active = state.active_preset_id.as_deref() == Some(id.as_str());
                let row_h = 28.0;
                let del_w = 24.0;
                fill_rounded_rect(
                    pixmap,
                    x * s,
                    cy * s,
                    (w - del_w - 4.0) * s,
                    row_h * s,
                    7.0 * s,
                    if active { pal.surface_2 } else { pal.surface },
                );
                stroke_rounded_rect(
                    pixmap,
                    x * s,
                    cy * s,
                    (w - del_w - 4.0) * s,
                    row_h * s,
                    7.0 * s,
                    if active { pal.lit } else { pal.line },
                    1.0 * s,
                );
                self.text.draw(
                    pixmap,
                    name,
                    (x + 10.0) * s,
                    (cy + 18.0) * s,
                    FontWeight::Medium,
                    10.5 * s,
                    pal.text,
                );
                state.hit_regions.push(HitRegion {
                    x,
                    y: cy,
                    w: w - del_w - 4.0,
                    h: row_h,
                    target: HitTarget::ApplyUserPreset(i),
                });

                let dx = x + w - del_w;
                let dhov = state.hovered == Some(HitTarget::DeleteUserPreset(i));
                fill_rounded_rect(
                    pixmap,
                    dx * s,
                    cy * s,
                    del_w * s,
                    row_h * s,
                    7.0 * s,
                    if dhov { pal.red } else { pal.surface },
                );
                self.text.draw_center(
                    pixmap,
                    "×",
                    (dx + del_w * 0.5) * s,
                    (cy + 18.5) * s,
                    FontWeight::SemiBold,
                    12.0 * s,
                    if dhov {
                        Rgba8::rgb(255, 255, 255)
                    } else {
                        pal.muted
                    },
                );
                state.hit_regions.push(HitRegion {
                    x: dx,
                    y: cy,
                    w: del_w,
                    h: row_h,
                    target: HitTarget::DeleteUserPreset(i),
                });
                cy += row_h + 5.0;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_versions_panel(
        &mut self,
        pixmap: &mut PixmapMut<'_>,
        s: f32,
        pal: &Palette,
        state: &mut DarkroomState,
        x: f32,
        mut cy: f32,
        w: f32,
    ) {
        self.text.draw(
            pixmap,
            "Save and compare non-destructive edit snapshots.",
            x * s,
            (cy + 10.0) * s,
            FontWeight::Regular,
            10.8 * s,
            pal.muted,
        );
        cy += 22.0;

        self.draw_action_button(
            pixmap,
            s,
            pal,
            state,
            x,
            cy,
            w,
            32.0,
            "+ Save Version Snapshot",
            HitTarget::SaveVersionSnapshot,
            false,
        );
        cy += 44.0;

        // Baseline "Original (Unedited)" card.
        let is_orig = state.recipe.is_identity();
        let orig_hov = state.hovered == Some(HitTarget::RestoreOriginalVersion);
        fill_rounded_rect(
            pixmap,
            x * s,
            cy * s,
            w * s,
            46.0 * s,
            9.0 * s,
            if is_orig || orig_hov {
                pal.surface_2
            } else {
                pal.surface
            },
        );
        stroke_rounded_rect(
            pixmap,
            x * s,
            cy * s,
            w * s,
            46.0 * s,
            9.0 * s,
            if is_orig { pal.lit } else { pal.line },
            1.0 * s,
        );
        self.text.draw(
            pixmap,
            "Original",
            (x + 12.0) * s,
            (cy + 19.0) * s,
            FontWeight::SemiBold,
            11.5 * s,
            pal.text,
        );
        self.text.draw(
            pixmap,
            "Unedited source baseline",
            (x + 12.0) * s,
            (cy + 35.0) * s,
            FontWeight::Regular,
            10.0 * s,
            pal.muted,
        );
        state.hit_regions.push(HitRegion {
            x,
            y: cy,
            w,
            h: 46.0,
            target: HitTarget::RestoreOriginalVersion,
        });
        cy += 54.0;

        if state.versions.is_empty() {
            self.text.draw(
                pixmap,
                "No named snapshots saved yet.",
                x * s,
                (cy + 12.0) * s,
                FontWeight::Regular,
                10.5 * s,
                pal.muted,
            );
            return;
        }

        self.text.draw(
            pixmap,
            "NAMED VERSIONS",
            x * s,
            (cy + 8.0) * s,
            FontWeight::SemiBold,
            9.8 * s,
            pal.muted,
        );
        cy += 16.0;

        let items: Vec<(usize, String, String, bool)> = state
            .versions
            .iter()
            .enumerate()
            .rev()
            .take(6)
            .map(|(i, v)| {
                (
                    i,
                    v.name.clone(),
                    v.recipe.modified_summary(),
                    v.recipe == state.recipe,
                )
            })
            .collect();

        for (idx, name, summary, is_current) in items {
            let row_h = 46.0;
            let del_w = 26.0;
            let card_w = w - del_w - 5.0;
            let hov = state.hovered == Some(HitTarget::RestoreVersion(idx));
            fill_rounded_rect(
                pixmap,
                x * s,
                cy * s,
                card_w * s,
                row_h * s,
                9.0 * s,
                if is_current || hov {
                    pal.surface_2
                } else {
                    pal.surface
                },
            );
            stroke_rounded_rect(
                pixmap,
                x * s,
                cy * s,
                card_w * s,
                row_h * s,
                9.0 * s,
                if is_current { pal.lit } else { pal.line },
                1.0 * s,
            );
            if is_current {
                fill_circle(pixmap, (x + 11.0) * s, (cy + 15.0) * s, 2.5 * s, pal.red);
            }
            self.text.draw(
                pixmap,
                &name,
                (x + if is_current { 19.0 } else { 12.0 }) * s,
                (cy + 19.0) * s,
                FontWeight::SemiBold,
                11.5 * s,
                pal.text,
            );
            self.text.draw(
                pixmap,
                &summary,
                (x + 12.0) * s,
                (cy + 35.0) * s,
                FontWeight::Regular,
                9.8 * s,
                pal.muted,
            );
            state.hit_regions.push(HitRegion {
                x,
                y: cy,
                w: card_w,
                h: row_h,
                target: HitTarget::RestoreVersion(idx),
            });

            let dx = x + card_w + 5.0;
            let dhov = state.hovered == Some(HitTarget::DeleteVersion(idx));
            fill_rounded_rect(
                pixmap,
                dx * s,
                cy * s,
                del_w * s,
                row_h * s,
                8.0 * s,
                if dhov { pal.red } else { pal.surface },
            );
            self.text.draw_center(
                pixmap,
                "×",
                (dx + del_w * 0.5) * s,
                (cy + 27.0) * s,
                FontWeight::SemiBold,
                13.0 * s,
                if dhov {
                    Rgba8::rgb(255, 255, 255)
                } else {
                    pal.muted
                },
            );
            state.hit_regions.push(HitRegion {
                x: dx,
                y: cy,
                w: del_w,
                h: row_h,
                target: HitTarget::DeleteVersion(idx),
            });
            cy += row_h + 6.0;
        }
    }

    fn draw_tool_rail(
        &mut self,
        pixmap: &mut PixmapMut<'_>,
        s: f32,
        pal: &Palette,
        state: &mut DarkroomState,
        rect: crate::Rect,
    ) {
        let x = rect.x as f32;
        let y = rect.y as f32;
        let w = rect.w as f32;
        let h = rect.h as f32;

        fill_rect(pixmap, x * s, y * s, w * s, h * s, pal.panel);
        fill_rect(pixmap, x * s, y * s, 1.0 * s, h * s, pal.line);

        let item_h = 38.0_f32;
        let mut cy = y + 8.0;
        for cat in ToolCategory::ALL {
            if cy + item_h > y + h {
                break;
            }
            let active = state.active_tool == cat;
            let hov = state.hovered == Some(HitTarget::ToolRail(cat));
            if active {
                // Single restrained ka-suite red indicator bar on active tool.
                fill_rounded_rect(
                    pixmap,
                    (x + 2.0) * s,
                    (cy + 8.0) * s,
                    2.5 * s,
                    22.0 * s,
                    1.25 * s,
                    pal.red,
                );
                fill_rounded_rect(
                    pixmap,
                    (x + 7.0) * s,
                    (cy + 4.0) * s,
                    (w - 13.0) * s,
                    30.0 * s,
                    8.0 * s,
                    pal.surface,
                );
            } else if hov {
                fill_rounded_rect(
                    pixmap,
                    (x + 7.0) * s,
                    (cy + 4.0) * s,
                    (w - 13.0) * s,
                    30.0 * s,
                    8.0 * s,
                    pal.surface_2,
                );
            }

            let icon = match cat {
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
            };
            let fg = if active || hov { pal.text } else { pal.muted };
            draw_icon(
                pixmap,
                icon,
                (x + (w - 17.0) * 0.5) * s,
                (cy + 10.5) * s,
                17.0 * s,
                fg,
                1.75,
            );
            state.hit_regions.push(HitRegion {
                x,
                y: cy,
                w,
                h: item_h,
                target: HitTarget::ToolRail(cat),
            });
            cy += item_h;
        }
    }

    fn draw_filmstrip(
        &mut self,
        pixmap: &mut PixmapMut<'_>,
        s: f32,
        pal: &Palette,
        state: &mut DarkroomState,
        rect: crate::Rect,
    ) {
        let x = rect.x as f32;
        let y = rect.y as f32;
        let w = rect.w as f32;
        let h = rect.h as f32;

        fill_rect(pixmap, x * s, y * s, w * s, h * s, pal.panel);
        fill_rect(pixmap, x * s, y * s, w * s, 1.0 * s, pal.line);

        // Register background filmstrip scroll region first so card hits sit on top.
        state.hit_regions.push(HitRegion {
            x,
            y,
            w,
            h,
            target: HitTarget::FilmstripArea,
        });

        if state.filmstrip.is_empty() {
            self.text.draw(
                pixmap,
                "Filmstrip · Open a folder or image to browse sibling photos (F to hide)",
                (x + 16.0) * s,
                (y + h * 0.5 + 4.0) * s,
                FontWeight::Regular,
                11.0 * s,
                pal.muted,
            );
            return;
        }

        let card_w = 110.0_f32;
        let card_h = (h - 14.0).clamp(46.0, 58.0);
        let gap = 8.0_f32;
        let total_w = state.filmstrip.len() as f32 * (card_w + gap) + 16.0;
        let max_scroll = (total_w - w).max(0.0);
        state.filmstrip_scroll = state.filmstrip_scroll.clamp(0.0, max_scroll);

        let cy = y + (h - card_h) * 0.5;
        let clip_x0 = (x + 6.0) * s;
        let clip_x1 = (x + w - 6.0) * s;

        for (i, item) in state.filmstrip.iter().enumerate() {
            let cx = x + 12.0 + i as f32 * (card_w + gap) - state.filmstrip_scroll;
            if cx + card_w < x + 6.0 {
                continue;
            }
            if cx > x + w - 6.0 {
                break;
            }
            let active = state.filmstrip_index == Some(i);
            let hovered = state.hovered == Some(HitTarget::FilmstripItem(i));
            let rejected = item.flag < 0;

            fill_rounded_rect(
                pixmap,
                cx * s,
                cy * s,
                card_w * s,
                card_h * s,
                7.0 * s,
                if active { pal.surface_2 } else { pal.surface },
            );

            // Real decoded thumbnail blit inset 2px inside the card.
            if let Some(ref thumb) = item.thumb {
                let tx = (cx + 2.0) * s;
                let ty = (cy + 2.0) * s;
                let tw = (card_w - 4.0) * s;
                let th = (card_h - 4.0) * s;
                blit_thumb(
                    pixmap,
                    thumb,
                    tx,
                    ty,
                    tw,
                    th,
                    clip_x0,
                    ty,
                    clip_x1,
                    ty + th,
                    rejected,
                );
            } else if rejected {
                fill_rounded_rect(
                    pixmap,
                    (cx + 2.0) * s,
                    (cy + 2.0) * s,
                    (card_w - 4.0) * s,
                    (card_h - 4.0) * s,
                    5.0 * s,
                    Rgba8::rgba(0, 0, 0, 90),
                );
            }

            // Soft dark bottom scrim bar for filename + stars legibility over any photo.
            let scrim_h = 18.0_f32;
            fill_rect(
                pixmap,
                (cx + 2.0).max(x + 6.0) * s,
                (cy + card_h - scrim_h - 2.0) * s,
                ((cx + card_w - 2.0).min(x + w - 6.0) - (cx + 2.0).max(x + 6.0)).max(0.0) * s,
                scrim_h * s,
                Rgba8::rgba(11, 11, 12, 188),
            );

            // Filename stem on bottom-left (truncated to fit cleanly next to stars).
            let stem = std::path::Path::new(&item.label)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&item.label);
            let max_chars = if item.rating >= 4 {
                9
            } else if item.rating > 0 {
                11
            } else {
                14
            };
            let short: String = stem.chars().take(max_chars).collect();
            self.text.draw(
                pixmap,
                &short,
                (cx + 6.0) * s,
                (cy + card_h - 6.5) * s,
                FontWeight::Medium,
                9.2 * s,
                if rejected {
                    Rgba8::rgb(175, 175, 182)
                } else {
                    Rgba8::rgb(244, 244, 246)
                },
            );

            // Crisp vector 5-point stars on bottom-right.
            if item.rating > 0 {
                let count = item.rating.min(5) as usize;
                let star_r = 3.2_f32;
                let step = 7.4_f32;
                let right_edge = cx + card_w - 7.5;
                let star_y = cy + card_h - 10.5;
                for st in 0..count {
                    let sx = right_edge - (count - 1 - st) as f32 * step;
                    draw_vector_star(pixmap, sx * s, star_y * s, star_r * s, pal.amber);
                }
            }

            // Pick / Reject pill badge on top-left.
            if item.flag != 0 {
                let badge_col = if item.flag > 0 {
                    Rgba8::rgba(46, 160, 88, 225)
                } else {
                    Rgba8::rgba(195, 58, 62, 225)
                };
                let badge_txt = if item.flag > 0 { "P" } else { "X" };
                fill_rounded_rect(
                    pixmap,
                    (cx + 5.0) * s,
                    (cy + 5.0) * s,
                    15.0 * s,
                    13.0 * s,
                    4.0 * s,
                    badge_col,
                );
                self.text.draw_center(
                    pixmap,
                    badge_txt,
                    (cx + 12.5) * s,
                    (cy + 14.5) * s,
                    FontWeight::SemiBold,
                    8.5 * s,
                    Rgba8::rgb(255, 255, 255),
                );
            }

            // #E8262D edited indicator dot on top-right.
            if item.edited {
                fill_circle(
                    pixmap,
                    (cx + card_w - 9.0) * s,
                    (cy + 10.0) * s,
                    3.2 * s,
                    pal.red,
                );
            }

            // Crisp outer selection / hover ring.
            let border_col = if active {
                pal.lit
            } else if hovered {
                pal.line_strong
            } else {
                pal.line
            };
            stroke_rounded_rect(
                pixmap,
                cx * s,
                cy * s,
                card_w * s,
                card_h * s,
                7.0 * s,
                border_col,
                if active { 1.8 * s } else { 1.0 * s },
            );

            state.hit_regions.push(HitRegion {
                x: cx.max(x + 6.0),
                y: cy,
                w: (cx + card_w).min(x + w - 6.0) - cx.max(x + 6.0),
                h: card_h,
                target: HitTarget::FilmstripItem(i),
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_slider(
        &mut self,
        pixmap: &mut PixmapMut<'_>,
        s: f32,
        pal: &Palette,
        state: &mut DarkroomState,
        id: SliderId,
        x: f32,
        y: f32,
        w: f32,
    ) {
        let spec = id.spec();
        let val = id.get(&state.recipe);
        let modified = (val - spec.default).abs() > 1e-3;
        let hovered = state.hovered == Some(HitTarget::Slider(id));

        // Top row: label (+ tiny red modified dot) on left, numeric value on right.
        self.text.draw(
            pixmap,
            spec.label,
            x * s,
            (y + 11.0) * s,
            FontWeight::Medium,
            11.5 * s,
            if modified || hovered {
                pal.text
            } else {
                pal.muted
            },
        );
        if modified {
            let lw = self.text.measure(spec.label, FontWeight::Medium, 11.5 * s) / s;
            fill_circle(pixmap, (x + lw + 6.0) * s, (y + 7.5) * s, 2.2 * s, pal.red);
        }
        let formatted = id.format_value(val);
        self.text.draw_right(
            pixmap,
            &formatted,
            (x + w) * s,
            (y + 11.0) * s,
            FontWeight::Medium,
            11.0 * s,
            if modified { pal.text } else { pal.muted },
        );

        // Track geometry.
        let track_y = y + 24.0;
        let track_h = 3.0;
        let norm = id.value_to_norm(val);
        let zero_norm = id.value_to_norm(spec.default);

        // Draw track background (color-semantic for Temp/Tint/Hue, crisp neutral otherwise).
        match spec.style {
            SliderTrackStyle::TempBlueAmber => {
                fill_gradient_bar(
                    pixmap,
                    x * s,
                    track_y * s,
                    w * s,
                    track_h * s,
                    Rgba8::rgb(0x4A, 0x8B, 0xD6),
                    Rgba8::rgb(0xDF, 0x9C, 0x45),
                );
            }
            SliderTrackStyle::TintGreenMagenta => {
                fill_gradient_bar(
                    pixmap,
                    x * s,
                    track_y * s,
                    w * s,
                    track_h * s,
                    Rgba8::rgb(0x52, 0xB3, 0x6A),
                    Rgba8::rgb(0xC8, 0x58, 0xB2),
                );
            }
            SliderTrackStyle::HueSpectrum => {
                fill_gradient_bar(
                    pixmap,
                    x * s,
                    track_y * s,
                    w * s,
                    track_h * s,
                    Rgba8::rgb(0xD6, 0x62, 0x5A),
                    Rgba8::rgb(0x5B, 0x96, 0xE0),
                );
            }
            _ => {
                fill_rounded_rect(
                    pixmap,
                    x * s,
                    track_y * s,
                    w * s,
                    track_h * s,
                    1.5 * s,
                    pal.surface_2,
                );
                // Active fill segment between default origin and current value.
                let x0 = x + zero_norm.min(norm) * w;
                let x1 = x + zero_norm.max(norm) * w;
                if x1 - x0 > 1.0 {
                    fill_rounded_rect(
                        pixmap,
                        x0 * s,
                        track_y * s,
                        (x1 - x0) * s,
                        track_h * s,
                        1.5 * s,
                        pal.lit,
                    );
                }
            }
        }

        // Center notch tick if bi-directional.
        if spec.min < 0.0 && spec.max > 0.0 {
            let zx = x + zero_norm * w;
            fill_rect(
                pixmap,
                (zx - 0.5) * s,
                (track_y - 2.0) * s,
                1.0 * s,
                7.0 * s,
                pal.line_strong,
            );
        }

        // Circular thumb.
        let thumb_x = x + norm * w;
        let thumb_y = track_y + track_h * 0.5;
        let r = if hovered { 6.5 } else { 5.5 };
        fill_circle(pixmap, thumb_x * s, thumb_y * s, (r + 1.5) * s, pal.panel);
        fill_circle(pixmap, thumb_x * s, thumb_y * s, r * s, pal.lit);

        state.hit_regions.push(HitRegion {
            x,
            y: y + 12.0,
            w,
            h: 24.0,
            target: HitTarget::Slider(id),
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_action_button(
        &mut self,
        pixmap: &mut PixmapMut<'_>,
        s: f32,
        pal: &Palette,
        state: &mut DarkroomState,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        label: &str,
        target: HitTarget,
        subtle_danger: bool,
    ) {
        let hov = state.hovered == Some(target);
        let bg = if subtle_danger && hov {
            pal.red
        } else if hov {
            pal.surface_2
        } else {
            pal.surface
        };
        let fg = if subtle_danger && hov {
            Rgba8::rgb(255, 255, 255)
        } else if subtle_danger {
            pal.red_text
        } else {
            pal.text
        };
        fill_rounded_rect(pixmap, x * s, y * s, w * s, h * s, 9.0 * s, bg);
        stroke_rounded_rect(
            pixmap,
            x * s,
            y * s,
            w * s,
            h * s,
            9.0 * s,
            pal.line,
            1.0 * s,
        );
        self.text.draw_center(
            pixmap,
            label,
            (x + w * 0.5) * s,
            (y + h * 0.5 + 4.0) * s,
            FontWeight::Medium,
            11.5 * s,
            fg,
        );
        state.hit_regions.push(HitRegion { x, y, w, h, target });
    }

    fn draw_export_modal(
        &mut self,
        pixmap: &mut PixmapMut<'_>,
        s: f32,
        pal: &Palette,
        state: &mut DarkroomState,
        win_w: f32,
        win_h: f32,
    ) {
        fill_rect(pixmap, 0.0, 0.0, win_w * s, win_h * s, pal.scrim);
        state.hit_regions.push(HitRegion {
            x: 0.0,
            y: 0.0,
            w: win_w,
            h: win_h,
            target: HitTarget::CloseModal,
        });

        let has_batch = state.filmstrip.len() > 1;
        let mw = 396.0;
        let mh = if has_batch { 354.0 } else { 290.0 };
        let mx = (win_w - mw) * 0.5;
        let my = (win_h - mh) * 0.5;
        fill_rounded_rect(pixmap, mx * s, my * s, mw * s, mh * s, 18.0 * s, pal.panel);
        stroke_rounded_rect(
            pixmap,
            mx * s,
            my * s,
            mw * s,
            mh * s,
            18.0 * s,
            pal.line_strong,
            1.0 * s,
        );
        // Absorb clicks inside modal.
        state.hit_regions.push(HitRegion {
            x: mx,
            y: my,
            w: mw,
            h: mh,
            target: HitTarget::Canvas,
        });

        let ix = mx + 22.0;
        let iw = mw - 44.0;
        let mut cy = my + 24.0;

        let is_batch = has_batch && state.export_scope != ExportScope::CurrentPhoto;
        fill_rounded_rect(pixmap, ix * s, cy * s, 3.0 * s, 15.0 * s, 1.5 * s, pal.red);
        self.text.draw(
            pixmap,
            if is_batch {
                "Batch Export"
            } else {
                "Export Image"
            },
            (ix + 10.0) * s,
            (cy + 13.0) * s,
            FontWeight::SemiBold,
            14.5 * s,
            pal.text,
        );
        cy += 34.0;

        // Scope selector when multiple sibling photos exist in the filmstrip.
        if has_batch {
            let total = state.filmstrip.len();
            let picked = state.filmstrip.iter().filter(|it| it.flag > 0).count();
            self.text.draw(
                pixmap,
                "SCOPE",
                ix * s,
                (cy + 8.0) * s,
                FontWeight::SemiBold,
                10.0 * s,
                pal.muted,
            );
            cy += 16.0;

            let all_label = format!("All ({total})");
            let pick_label = format!("Picked ({picked})");
            let scopes = [
                ("This Photo", ExportScope::CurrentPhoto),
                (all_label.as_str(), ExportScope::AllInFolder),
                (pick_label.as_str(), ExportScope::PickedOnly),
            ];
            let sw = (iw - 12.0) / 3.0;
            for (i, (label, scope)) in scopes.iter().enumerate() {
                let bx = ix + i as f32 * (sw + 6.0);
                let active = state.export_scope == *scope;
                fill_rounded_rect(
                    pixmap,
                    bx * s,
                    cy * s,
                    sw * s,
                    28.0 * s,
                    8.0 * s,
                    if active { pal.lit } else { pal.surface },
                );
                self.text.draw_center(
                    pixmap,
                    label,
                    (bx + sw * 0.5) * s,
                    (cy + 18.0) * s,
                    FontWeight::Medium,
                    10.5 * s,
                    if active { pal.on_lit } else { pal.text },
                );
                state.hit_regions.push(HitRegion {
                    x: bx,
                    y: cy,
                    w: sw,
                    h: 28.0,
                    target: HitTarget::ExportScope(*scope),
                });
            }
            cy += 42.0;
        }

        // Format selector (JPEG / PNG).
        self.text.draw(
            pixmap,
            "FORMAT",
            ix * s,
            (cy + 8.0) * s,
            FontWeight::SemiBold,
            10.0 * s,
            pal.muted,
        );
        cy += 16.0;
        let fw = (iw - 8.0) * 0.5;
        for (i, (label, fmt)) in [
            ("JPEG", ExportFormat::Jpeg),
            ("PNG (Lossless)", ExportFormat::Png),
        ]
        .iter()
        .enumerate()
        {
            let bx = ix + i as f32 * (fw + 8.0);
            let active = state.export_options.format == *fmt;
            fill_rounded_rect(
                pixmap,
                bx * s,
                cy * s,
                fw * s,
                30.0 * s,
                8.0 * s,
                if active { pal.lit } else { pal.surface },
            );
            self.text.draw_center(
                pixmap,
                label,
                (bx + fw * 0.5) * s,
                (cy + 19.0) * s,
                FontWeight::Medium,
                11.5 * s,
                if active { pal.on_lit } else { pal.text },
            );
            state.hit_regions.push(HitRegion {
                x: bx,
                y: cy,
                w: fw,
                h: 30.0,
                target: HitTarget::ExportFormat(*fmt),
            });
        }
        cy += 44.0;

        // Quality slider (for JPEG).
        let q = state.export_options.quality;
        self.text.draw(
            pixmap,
            "JPEG QUALITY",
            ix * s,
            (cy + 8.0) * s,
            FontWeight::SemiBold,
            10.0 * s,
            pal.muted,
        );
        self.text.draw_right(
            pixmap,
            &format!("{q}%"),
            (ix + iw) * s,
            (cy + 8.0) * s,
            FontWeight::Medium,
            11.0 * s,
            pal.text,
        );
        let ty = cy + 18.0;
        fill_rounded_rect(
            pixmap,
            ix * s,
            ty * s,
            iw * s,
            3.0 * s,
            1.5 * s,
            pal.surface_2,
        );
        let qn = ((q as f32 - 50.0) / 50.0).clamp(0.0, 1.0);
        fill_rounded_rect(
            pixmap,
            ix * s,
            ty * s,
            (iw * qn) * s,
            3.0 * s,
            1.5 * s,
            pal.lit,
        );
        fill_circle(pixmap, (ix + iw * qn) * s, (ty + 1.5) * s, 6.0 * s, pal.lit);
        state.hit_regions.push(HitRegion {
            x: ix,
            y: cy + 8.0,
            w: iw,
            h: 22.0,
            target: HitTarget::ExportQualitySlider,
        });
        cy += 38.0;

        // Max Long Edge selector.
        self.text.draw(
            pixmap,
            "RESOLUTION",
            ix * s,
            (cy + 8.0) * s,
            FontWeight::SemiBold,
            10.0 * s,
            pal.muted,
        );
        cy += 16.0;
        let opts: [(&str, Option<u32>); 4] = [
            ("Full", None),
            ("3840px", Some(3840)),
            ("2048px", Some(2048)),
            ("1280px", Some(1280)),
        ];
        let ow = (iw - 18.0) / 4.0;
        for (i, (label, limit)) in opts.iter().enumerate() {
            let bx = ix + i as f32 * (ow + 6.0);
            let active = state.export_options.max_long_edge == *limit;
            fill_rounded_rect(
                pixmap,
                bx * s,
                cy * s,
                ow * s,
                28.0 * s,
                8.0 * s,
                if active { pal.lit } else { pal.surface },
            );
            self.text.draw_center(
                pixmap,
                label,
                (bx + ow * 0.5) * s,
                (cy + 18.0) * s,
                FontWeight::Medium,
                10.5 * s,
                if active { pal.on_lit } else { pal.text },
            );
            state.hit_regions.push(HitRegion {
                x: bx,
                y: cy,
                w: ow,
                h: 28.0,
                target: HitTarget::ExportLongEdge(*limit),
            });
        }
        cy += 44.0;

        // Confirm & Cancel buttons.
        let confirm_w = 156.0;
        let confirm_x = ix + iw - confirm_w;
        fill_rounded_rect(
            pixmap,
            confirm_x * s,
            cy * s,
            confirm_w * s,
            34.0 * s,
            10.0 * s,
            pal.red,
        );
        self.text.draw_center(
            pixmap,
            if is_batch {
                "Batch Export..."
            } else {
                "Save Export..."
            },
            (confirm_x + confirm_w * 0.5) * s,
            (cy + 21.0) * s,
            FontWeight::SemiBold,
            12.0 * s,
            Rgba8::rgb(255, 255, 255),
        );
        state.hit_regions.push(HitRegion {
            x: confirm_x,
            y: cy,
            w: confirm_w,
            h: 34.0,
            target: HitTarget::ExportConfirm,
        });

        self.draw_action_button(
            pixmap,
            s,
            pal,
            state,
            ix,
            cy,
            90.0,
            34.0,
            "Cancel",
            HitTarget::CloseModal,
            false,
        );
    }

    fn draw_shortcuts_modal(
        &mut self,
        pixmap: &mut PixmapMut<'_>,
        s: f32,
        pal: &Palette,
        state: &mut DarkroomState,
        win_w: f32,
        win_h: f32,
    ) {
        fill_rect(pixmap, 0.0, 0.0, win_w * s, win_h * s, pal.scrim);
        state.hit_regions.push(HitRegion {
            x: 0.0,
            y: 0.0,
            w: win_w,
            h: win_h,
            target: HitTarget::CloseModal,
        });

        let mw = 460.0;
        let mh = 484.0;
        let mx = (win_w - mw) * 0.5;
        let my = (win_h - mh) * 0.5;
        fill_rounded_rect(pixmap, mx * s, my * s, mw * s, mh * s, 20.0 * s, pal.panel);
        stroke_rounded_rect(
            pixmap,
            mx * s,
            my * s,
            mw * s,
            mh * s,
            20.0 * s,
            pal.line_strong,
            1.0 * s,
        );

        let ix = mx + 24.0;
        let iw = mw - 48.0;
        let mut cy = my + 24.0;

        fill_rounded_rect(pixmap, ix * s, cy * s, 3.0 * s, 15.0 * s, 1.5 * s, pal.red);
        self.text.draw(
            pixmap,
            "Keyboard Shortcuts",
            (ix + 10.0) * s,
            (cy + 13.0) * s,
            FontWeight::SemiBold,
            14.5 * s,
            pal.text,
        );
        self.text.draw_right(
            pixmap,
            "Esc to close",
            (ix + iw) * s,
            (cy + 12.0) * s,
            FontWeight::Regular,
            11.0 * s,
            pal.muted,
        );
        cy += 32.0;

        for row in SHORTCUTS {
            self.text.draw(
                pixmap,
                row.description,
                ix * s,
                (cy + 12.0) * s,
                FontWeight::Regular,
                11.5 * s,
                pal.text,
            );
            let kw =
                (self.text.measure(row.keys, FontWeight::Medium, 10.5 * s) / s + 14.0).max(36.0);
            let kx = ix + iw - kw;
            fill_rounded_rect(
                pixmap,
                kx * s,
                (cy - 1.0) * s,
                kw * s,
                19.0 * s,
                6.0 * s,
                pal.surface,
            );
            stroke_rounded_rect(
                pixmap,
                kx * s,
                (cy - 1.0) * s,
                kw * s,
                19.0 * s,
                6.0 * s,
                pal.line,
                1.0 * s,
            );
            self.text.draw_center(
                pixmap,
                row.keys,
                (kx + kw * 0.5) * s,
                (cy + 12.0) * s,
                FontWeight::Medium,
                10.5 * s,
                pal.muted,
            );
            cy += 24.0;
        }
    }

    fn draw_toast(
        &mut self,
        pixmap: &mut PixmapMut<'_>,
        s: f32,
        pal: &Palette,
        msg: &str,
        canvas: crate::Rect,
    ) {
        let tw =
            (self.text.measure(msg, FontWeight::Medium, 11.5 * s) / s + 38.0).clamp(120.0, 420.0);
        let th = 32.0;
        let tx = canvas.x as f32 + (canvas.w as f32 - tw) * 0.5;
        let ty = canvas.y as f32 + canvas.h as f32 - th - 16.0;
        fill_rounded_rect(pixmap, tx * s, ty * s, tw * s, th * s, 15.0 * s, pal.panel);
        stroke_rounded_rect(
            pixmap,
            tx * s,
            ty * s,
            tw * s,
            th * s,
            15.0 * s,
            pal.line_strong,
            1.0 * s,
        );
        fill_circle(
            pixmap,
            (tx + 14.0) * s,
            (ty + th * 0.5) * s,
            3.2 * s,
            pal.red,
        );
        self.text.draw(
            pixmap,
            msg,
            (tx + 24.0) * s,
            (ty + 20.0) * s,
            FontWeight::Medium,
            11.5 * s,
            pal.text,
        );
    }

    fn draw_error_banner(
        &mut self,
        pixmap: &mut PixmapMut<'_>,
        s: f32,
        pal: &Palette,
        err: &str,
        canvas: crate::Rect,
    ) {
        let bw = 420.0_f32.min(canvas.w as f32 - 32.0);
        let bh = 56.0;
        let bx = canvas.x as f32 + (canvas.w as f32 - bw) * 0.5;
        let by = canvas.y as f32 + 24.0;
        fill_rounded_rect(pixmap, bx * s, by * s, bw * s, bh * s, 12.0 * s, pal.panel);
        stroke_rounded_rect(
            pixmap,
            bx * s,
            by * s,
            bw * s,
            bh * s,
            12.0 * s,
            pal.red,
            1.2 * s,
        );
        self.text.draw(
            pixmap,
            "Unable to open image",
            (bx + 14.0) * s,
            (by + 22.0) * s,
            FontWeight::SemiBold,
            12.0 * s,
            pal.red_text,
        );
        self.text.draw(
            pixmap,
            err,
            (bx + 14.0) * s,
            (by + 42.0) * s,
            FontWeight::Regular,
            11.0 * s,
            pal.muted,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_top_icon_btn(
    pixmap: &mut PixmapMut<'_>,
    s: f32,
    pal: &Palette,
    state: &mut DarkroomState,
    x: f32,
    w: f32,
    icon: Icon,
    active: bool,
    enabled: bool,
    target: HitTarget,
) {
    let hov = enabled && state.hovered == Some(target);
    if active {
        fill_rounded_rect(
            pixmap,
            x * s,
            6.0 * s,
            w * s,
            26.0 * s,
            7.0 * s,
            pal.surface,
        );
        stroke_rounded_rect(
            pixmap,
            x * s,
            6.0 * s,
            w * s,
            26.0 * s,
            7.0 * s,
            pal.line_strong,
            1.0 * s,
        );
    } else if hov {
        fill_rounded_rect(
            pixmap,
            x * s,
            6.0 * s,
            w * s,
            26.0 * s,
            7.0 * s,
            pal.surface_2,
        );
    }
    let color = if !enabled {
        pal.faint
    } else if active || hov {
        pal.text
    } else {
        pal.muted
    };
    draw_icon(
        pixmap,
        icon,
        (x + (w - 15.0) * 0.5) * s,
        11.5 * s,
        15.0 * s,
        color,
        1.75,
    );
    if active {
        fill_circle(pixmap, (x + w * 0.5) * s, 30.0 * s, 1.8 * s, pal.red);
    }
    if enabled {
        state.hit_regions.push(HitRegion {
            x,
            y: 6.0,
            w,
            h: 26.0,
            target,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_canvas_badge(
    text: &mut TextRenderer,
    pixmap: &mut PixmapMut<'_>,
    s: f32,
    pal: &Palette,
    x: f32,
    y: f32,
    label: &str,
    accent_dot: bool,
) {
    let w = if accent_dot { 56.0 } else { 64.0 };
    fill_rounded_rect(pixmap, x * s, y * s, w * s, 22.0 * s, 11.0 * s, pal.panel);
    stroke_rounded_rect(
        pixmap,
        x * s,
        y * s,
        w * s,
        22.0 * s,
        11.0 * s,
        pal.line_strong,
        1.0 * s,
    );
    if accent_dot {
        fill_circle(pixmap, (x + 10.0) * s, (y + 11.0) * s, 2.5 * s, pal.red);
        text.draw(
            pixmap,
            label,
            (x + 17.0) * s,
            (y + 14.5) * s,
            FontWeight::SemiBold,
            9.5 * s,
            pal.text,
        );
    } else {
        text.draw_center(
            pixmap,
            label,
            (x + w * 0.5) * s,
            (y + 14.5) * s,
            FontWeight::SemiBold,
            9.5 * s,
            pal.muted,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_histogram_card(
    pixmap: &mut PixmapMut<'_>,
    s: f32,
    pal: &Palette,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    hist: Option<&Histogram256>,
    show_clipping: bool,
) {
    fill_rounded_rect(pixmap, x * s, y * s, w * s, h * s, 10.0 * s, pal.surface);
    stroke_rounded_rect(
        pixmap,
        x * s,
        y * s,
        w * s,
        h * s,
        10.0 * s,
        pal.line,
        1.0 * s,
    );

    // Subtle tonal zone guide hairlines (Blacks | Shadows | Midtones | Highlights | Whites).
    for i in 1..4 {
        let gx = x + w * (i as f32 / 4.0);
        fill_rect(
            pixmap,
            gx * s,
            (y + 6.0) * s,
            1.0 * s,
            (h - 12.0) * s,
            pal.line,
        );
    }

    let Some(hist) = hist else {
        return;
    };
    let peak = hist.peak_interior().max(1) as f32;
    let gx0 = (x + 6.0) * s;
    let gy_base = (y + h - 6.0) * s;
    let gw = (w - 12.0) * s;
    let gh = (h - 18.0) * s;

    for (bins, fill_col, stroke_col) in [
        (
            &hist.r,
            Rgba8::rgba(0xE8, 0x45, 0x45, 76),
            Rgba8::rgba(0xE8, 0x45, 0x45, 210),
        ),
        (
            &hist.g,
            Rgba8::rgba(0x4E, 0xC2, 0x6E, 76),
            Rgba8::rgba(0x4E, 0xC2, 0x6E, 210),
        ),
        (
            &hist.b,
            Rgba8::rgba(0x4D, 0x8E, 0xF0, 76),
            Rgba8::rgba(0x4D, 0x8E, 0xF0, 210),
        ),
    ] {
        let mut pb = PathBuilder::new();
        pb.move_to(gx0, gy_base);
        for i in 0..64 {
            // 4-bin smoothed bucket for clean anti-aliased histogram curves.
            let sum = bins[i * 4] + bins[i * 4 + 1] + bins[i * 4 + 2] + bins[i * 4 + 3];
            let norm = ((sum as f32 * 0.25) / peak).min(1.0);
            let px = gx0 + (i as f32 / 63.0) * gw;
            let py = gy_base - norm * gh;
            pb.line_to(px, py);
        }
        pb.line_to(gx0 + gw, gy_base);
        pb.close();
        if let Some(path) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color(to_color(fill_col));
            paint.anti_alias = true;
            pixmap.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );

            paint.set_color(to_color(stroke_col));
            let stroke = Stroke {
                width: 1.1 * s,
                ..Stroke::default()
            };
            pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        }
    }

    // Clipping warning triangles in top corners (Shadow blue / Highlight red).
    let sh_col = if hist.shadow_clipped > 0 && show_clipping {
        Rgba8::rgb(0x3B, 0x82, 0xF6)
    } else if hist.shadow_clipped > 0 {
        pal.muted
    } else {
        pal.faint
    };
    let hi_col = if hist.highlight_clipped > 0 && show_clipping {
        pal.red
    } else if hist.highlight_clipped > 0 {
        pal.muted
    } else {
        pal.faint
    };
    fill_circle(pixmap, (x + 10.0) * s, (y + 10.0) * s, 3.0 * s, sh_col);
    fill_circle(pixmap, (x + w - 10.0) * s, (y + 10.0) * s, 3.0 * s, hi_col);
}

/// Draws the miniature split-K Kalab brand icon tile.
fn draw_mini_kalab_mark(pixmap: &mut PixmapMut<'_>, x: f32, y: f32, size: f32, pal: &Palette) {
    fill_rounded_rect(pixmap, x, y, size, size, size * 0.22, pal.surface);
    let sc = size / 1024.0;
    let t = Transform::from_scale(sc, sc).post_translate(x, y);
    let mut paint = Paint::default();
    paint.set_color(to_color(pal.text));
    paint.anti_alias = true;
    let stroke = Stroke {
        width: 78.0,
        line_cap: tiny_skia::LineCap::Round,
        ..Stroke::default()
    };
    let mut pb = PathBuilder::new();
    pb.move_to(327.4, 268.0);
    pb.line_to(327.4, 756.0);
    pb.move_to(497.2, 445.4);
    pb.line_to(688.6, 268.0);
    pb.move_to(497.2, 578.6);
    pb.line_to(688.6, 756.0);
    if let Some(path) = pb.finish() {
        pixmap.stroke_path(&path, &paint, &stroke, t, None);
    }
    fill_circle(pixmap, x + 425.4 * sc, y + 512.0 * sc, 54.0 * sc, pal.red);
}

#[allow(clippy::too_many_arguments)]
fn blit_frame(
    pixmap: &mut PixmapMut<'_>,
    edited: &RenderedFrame,
    original: Option<&RenderedFrame>,
    split_x: Option<i32>,
    dx: f32,
    dy: f32,
    dw: f32,
    dh: f32,
    clip_x0: f32,
    clip_y0: f32,
    clip_x1: f32,
    clip_y1: f32,
) {
    if dw <= 0.5 || dh <= 0.5 {
        return;
    }
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let x0 = (dx.floor() as i32).max(clip_x0.floor() as i32).max(0);
    let y0 = (dy.floor() as i32).max(clip_y0.floor() as i32).max(0);
    let x1 = ((dx + dw).ceil() as i32).min(clip_x1.ceil() as i32).min(pw);
    let y1 = ((dy + dh).ceil() as i32).min(clip_y1.ceil() as i32).min(ph);
    if x0 >= x1 || y0 >= y1 {
        return;
    }

    let data = pixmap.data_mut();
    let sw = edited.width as f32;
    let sh = edited.height as f32;
    let sw_max = edited.width.saturating_sub(1) as usize;
    let sh_max = edited.height.saturating_sub(1) as usize;

    for py in y0..y1 {
        let v = ((py as f32 + 0.5 - dy) / dh).clamp(0.0, 1.0);
        let sy = (v * (sh - 1.0)).clamp(0.0, sh - 1.0);
        let sy0 = sy.floor() as usize;
        let sy1 = (sy0 + 1).min(sh_max);
        let fy = sy - sy0 as f32;
        let dst_row = (py as usize) * (pw as usize);

        for px in x0..x1 {
            let u = ((px as f32 + 0.5 - dx) / dw).clamp(0.0, 1.0);
            let sx = (u * (sw - 1.0)).clamp(0.0, sw - 1.0);
            let sx0 = sx.floor() as usize;
            let sx1 = (sx0 + 1).min(sw_max);
            let fx = sx - sx0 as f32;

            let frame = if let (Some(sx_div), Some(orig)) = (split_x, original)
                && px < sx_div
                && orig.width == edited.width
                && orig.height == edited.height
            {
                orig
            } else {
                edited
            };

            let w = frame.width as usize;
            let i00 = (sy0 * w + sx0) * 4;
            let i10 = (sy0 * w + sx1) * 4;
            let i01 = (sy1 * w + sx0) * 4;
            let i11 = (sy1 * w + sx1) * 4;

            let d = (dst_row + px as usize) * 4;
            for c in 0..3 {
                let top = frame.rgba[i00 + c] as f32
                    + (frame.rgba[i10 + c] as f32 - frame.rgba[i00 + c] as f32) * fx;
                let bot = frame.rgba[i01 + c] as f32
                    + (frame.rgba[i11 + c] as f32 - frame.rgba[i01 + c] as f32) * fx;
                data[d + c] = (top + (bot - top) * fy + 0.5) as u8;
            }
            data[d + 3] = 255;
        }
    }
}

fn to_color(c: Rgba8) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, c.a)
}

fn fill_rect(pixmap: &mut PixmapMut<'_>, x: f32, y: f32, w: f32, h: f32, col: Rgba8) {
    let Some(r) = SkiaRect::from_xywh(x, y, w.max(0.1), h.max(0.1)) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(to_color(col));
    paint.anti_alias = false;
    pixmap.fill_rect(r, &paint, Transform::identity(), None);
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish()
}

fn fill_rounded_rect(
    pixmap: &mut PixmapMut<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    col: Rgba8,
) {
    let Some(path) = rounded_rect_path(x, y, w, h, r) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(to_color(col));
    paint.anti_alias = true;
    pixmap.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

#[allow(clippy::too_many_arguments)]
fn stroke_rounded_rect(
    pixmap: &mut PixmapMut<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    col: Rgba8,
    width: f32,
) {
    let Some(path) = rounded_rect_path(x + 0.5, y + 0.5, (w - 1.0).max(0.5), (h - 1.0).max(0.5), r)
    else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(to_color(col));
    paint.anti_alias = true;
    let stroke = Stroke {
        width,
        ..Stroke::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
}

fn fill_circle(pixmap: &mut PixmapMut<'_>, cx: f32, cy: f32, r: f32, col: Rgba8) {
    let Some(path) = PathBuilder::from_circle(cx, cy, r) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(to_color(col));
    paint.anti_alias = true;
    pixmap.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

fn stroke_circle(pixmap: &mut PixmapMut<'_>, cx: f32, cy: f32, r: f32, col: Rgba8, width: f32) {
    let Some(path) = PathBuilder::from_circle(cx, cy, r) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(to_color(col));
    paint.anti_alias = true;
    let stroke = Stroke {
        width,
        ..Stroke::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
}

fn fill_gradient_bar(
    pixmap: &mut PixmapMut<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    left: Rgba8,
    right: Rgba8,
) {
    let Some(path) = rounded_rect_path(x, y, w, h, h * 0.5) else {
        return;
    };
    let Some(shader) = LinearGradient::new(
        Point::from_xy(x, y),
        Point::from_xy(x + w, y),
        vec![
            GradientStop::new(0.0, to_color(left)),
            GradientStop::new(1.0, to_color(right)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) else {
        return;
    };
    let paint = Paint {
        shader,
        anti_alias: true,
        ..Paint::default()
    };
    pixmap.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

fn draw_line(
    pixmap: &mut PixmapMut<'_>,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    col: Rgba8,
    width: f32,
) {
    let mut pb = PathBuilder::new();
    pb.move_to(x0, y0);
    pb.line_to(x1, y1);
    let Some(path) = pb.finish() else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(to_color(col));
    paint.anti_alias = true;
    let stroke = Stroke {
        width,
        line_cap: tiny_skia::LineCap::Round,
        ..Stroke::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
}

#[allow(clippy::too_many_arguments)]
fn draw_sampled_curve<F>(
    pixmap: &mut PixmapMut<'_>,
    s: f32,
    gx: f32,
    gy: f32,
    gw: f32,
    gh: f32,
    col: Rgba8,
    width: f32,
    eval: F,
) where
    F: Fn(f32) -> f32,
{
    const STEPS: usize = 64;
    let mut pb = PathBuilder::new();
    for i in 0..=STEPS {
        let t = i as f32 / STEPS as f32;
        let y_val = eval(t).clamp(0.0, 1.0);
        let px = (gx + t * gw) * s;
        let py = (gy + (1.0 - y_val) * gh) * s;
        if i == 0 {
            pb.move_to(px, py);
        } else {
            pb.line_to(px, py);
        }
    }
    let Some(path) = pb.finish() else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(to_color(col));
    paint.anti_alias = true;
    let stroke = Stroke {
        width: width * s,
        line_cap: tiny_skia::LineCap::Round,
        line_join: tiny_skia::LineJoin::Round,
        ..Stroke::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
}

/// Renders a smooth, perceptually balanced HSV grading disc with anti-aliased edges.
fn draw_hsv_color_disc(pixmap: &mut PixmapMut<'_>, cx: f32, cy: f32, r: f32, pal: &Palette) {
    if r <= 1.0 {
        return;
    }
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let x0 = ((cx - r - 1.5).floor() as i32).max(0);
    let y0 = ((cy - r - 1.5).floor() as i32).max(0);
    let x1 = ((cx + r + 1.5).ceil() as i32).min(pw);
    let y1 = ((cy + r + 1.5).ceil() as i32).min(ph);
    if x0 >= x1 || y0 >= y1 {
        return;
    }

    // Center neutral tone matches the active theme's surface polarity while keeping chroma vivid.
    let is_light = pal.panel.r > 128;
    let center_l = if is_light { 0.88_f32 } else { 0.24_f32 };
    let rim_v = if is_light { 0.84_f32 } else { 0.72_f32 };
    let inv_r = 1.0 / r;
    let data = pixmap.data_mut();

    for py in y0..y1 {
        let dy = (py as f32 + 0.5) - cy;
        let row = (py as usize) * (pw as usize);
        for px in x0..x1 {
            let dx = (px as f32 + 0.5) - cx;
            let dist = dx.hypot(dy);
            if dist > r + 1.0 {
                continue;
            }
            let cov = (r + 0.5 - dist).clamp(0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }
            let radial = (dist * inv_r).clamp(0.0, 1.0);
            // Match wheel puck polar convention: angle 0 = +X, CCW increases hue (screen -Y = +sin).
            let mut hue = (-dy).atan2(dx).to_degrees();
            if hue < 0.0 {
                hue += 360.0;
            }
            let sat_curve = radial.powf(0.85);
            let hsv = hsv_to_srgb(hue, sat_curve * 0.82, rim_v);
            // Blend softly from neutral theme center to chromatic rim for Lightroom-grade legibility.
            let mix = radial.powf(0.75);
            let sr = (center_l * (1.0 - mix) + hsv[0] * mix) * 255.0;
            let sg = (center_l * (1.0 - mix) + hsv[1] * mix) * 255.0;
            let sb = (center_l * (1.0 - mix) + hsv[2] * mix) * 255.0;

            let idx = (row + px as usize) * 4;
            let inv = 1.0 - cov;
            data[idx] = (data[idx] as f32 * inv + sr * cov + 0.5).clamp(0.0, 255.0) as u8;
            data[idx + 1] = (data[idx + 1] as f32 * inv + sg * cov + 0.5).clamp(0.0, 255.0) as u8;
            data[idx + 2] = (data[idx + 2] as f32 * inv + sb * cov + 0.5).clamp(0.0, 255.0) as u8;
            data[idx + 3] = 255;
        }
    }
}

/// Draws a crisp anti-aliased 5-point vector star (never relies on font star glyphs).
fn draw_vector_star(pixmap: &mut PixmapMut<'_>, cx: f32, cy: f32, outer_r: f32, col: Rgba8) {
    let inner_r = outer_r * 0.42;
    let mut pb = PathBuilder::new();
    for i in 0..10 {
        let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * (std::f32::consts::PI / 5.0);
        let rad = if i % 2 == 0 { outer_r } else { inner_r };
        let px = cx + angle.cos() * rad;
        let py = cy + angle.sin() * rad;
        if i == 0 {
            pb.move_to(px, py);
        } else {
            pb.line_to(px, py);
        }
    }
    pb.close();
    let Some(path) = pb.finish() else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(to_color(col));
    paint.anti_alias = true;
    pixmap.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

/// Bilinear center-crop (aspect-fill) blit for filmstrip thumbnails.
#[allow(clippy::too_many_arguments)]
fn blit_thumb(
    pixmap: &mut PixmapMut<'_>,
    thumb: &ThumbImage,
    dx: f32,
    dy: f32,
    dw: f32,
    dh: f32,
    clip_x0: f32,
    clip_y0: f32,
    clip_x1: f32,
    clip_y1: f32,
    dimmed: bool,
) {
    if dw <= 0.5 || dh <= 0.5 || thumb.width == 0 || thumb.height == 0 {
        return;
    }
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let x0 = (dx.floor() as i32).max(clip_x0.floor() as i32).max(0);
    let y0 = (dy.floor() as i32).max(clip_y0.floor() as i32).max(0);
    let x1 = ((dx + dw).ceil() as i32).min(clip_x1.ceil() as i32).min(pw);
    let y1 = ((dy + dh).ceil() as i32).min(clip_y1.ceil() as i32).min(ph);
    if x0 >= x1 || y0 >= y1 {
        return;
    }

    let sw = thumb.width as f32;
    let sh = thumb.height as f32;
    let src_aspect = sw / sh;
    let dst_aspect = dw / dh;
    let (u0, u_span, v0, v_span) = if src_aspect > dst_aspect {
        let span = dst_aspect / src_aspect;
        ((1.0 - span) * 0.5, span, 0.0, 1.0)
    } else {
        let span = src_aspect / dst_aspect;
        (0.0, 1.0, (1.0 - span) * 0.5, span)
    };

    let tw_usize = thumb.width as usize;
    let sw_max = thumb.width.saturating_sub(1) as usize;
    let sh_max = thumb.height.saturating_sub(1) as usize;
    let dim_scale = if dimmed { 0.45_f32 } else { 1.0_f32 };
    let data = pixmap.data_mut();

    for py in y0..y1 {
        let v = (v0 + ((py as f32 + 0.5 - dy) / dh).clamp(0.0, 1.0) * v_span).clamp(0.0, 1.0);
        let sy = (v * (sh - 1.0)).clamp(0.0, sh - 1.0);
        let sy0 = sy.floor() as usize;
        let sy1 = (sy0 + 1).min(sh_max);
        let fy = sy - sy0 as f32;
        let dst_row = (py as usize) * (pw as usize);

        for px in x0..x1 {
            let u = (u0 + ((px as f32 + 0.5 - dx) / dw).clamp(0.0, 1.0) * u_span).clamp(0.0, 1.0);
            let sx = (u * (sw - 1.0)).clamp(0.0, sw - 1.0);
            let sx0 = sx.floor() as usize;
            let sx1 = (sx0 + 1).min(sw_max);
            let fx = sx - sx0 as f32;

            let i00 = (sy0 * tw_usize + sx0) * 4;
            let i10 = (sy0 * tw_usize + sx1) * 4;
            let i01 = (sy1 * tw_usize + sx0) * 4;
            let i11 = (sy1 * tw_usize + sx1) * 4;
            let d = (dst_row + px as usize) * 4;
            for c in 0..3 {
                let top = thumb.rgba[i00 + c] as f32
                    + (thumb.rgba[i10 + c] as f32 - thumb.rgba[i00 + c] as f32) * fx;
                let bot = thumb.rgba[i01 + c] as f32
                    + (thumb.rgba[i11 + c] as f32 - thumb.rgba[i01 + c] as f32) * fx;
                data[d + c] = ((top + (bot - top) * fy) * dim_scale + 0.5) as u8;
            }
            data[d + 3] = 255;
        }
    }
}
