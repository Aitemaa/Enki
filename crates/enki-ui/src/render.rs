//! Pure-Rust `tiny-skia` + Archivo darkroom renderer for Enki Darkroom (native window & offscreen PNG).

use std::time::Instant;

use enki_codec::ExportFormat;
use enki_core::actions::SHORTCUTS;
use enki_core::lut::BuiltinLut;
use enki_core::recipe::{AspectPreset, HslChannel, LutPlacement};
use enki_core::slider::{SliderId, SliderTrackStyle};
use enki_core::theme::{Palette, Rgba8};
use enki_engine::{Histogram256, RenderedFrame};
use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Paint, Path, PathBuilder, Pixmap, PixmapMut,
    Point, Rect as SkiaRect, SpreadMode, Stroke, Transform,
};

use crate::icons::{Icon, draw_icon};
use crate::state::{CanvasMat, DarkroomState, HitRegion, HitTarget};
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

    /// Renders the full Enki darkroom UI into `pixmap` (`phys_w x phys_h`) at `scale` DPI factor,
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

        // Mini split-E icon tile on top-left.
        draw_mini_enki_mark(pixmap, 12.0 * s, 8.0 * s, 22.0 * s, pal);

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

        // Export button (signature lit/red pill).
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
            draw_mini_enki_mark(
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
            ToolCategory::Light => "LIGHT",
            ToolCategory::Color => "COLOR & HSL MIXER",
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
            ToolCategory::Light | ToolCategory::Color | ToolCategory::Lut | ToolCategory::Crop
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

        cy += 24.0;

        // 3. Panel content by active tool category.
        match state.active_tool {
            ToolCategory::Light => {
                for id in SliderId::LIGHT_SLIDERS {
                    self.draw_slider(pixmap, s, pal, state, id, inner_x, cy, inner_w);
                    cy += 42.0;
                }
            }
            ToolCategory::Color => {
                for id in SliderId::COLOR_SLIDERS {
                    self.draw_slider(pixmap, s, pal, state, id, inner_x, cy, inner_w);
                    cy += 40.0;
                }
                cy += 4.0;
                fill_rect(pixmap, inner_x * s, cy * s, inner_w * s, 1.0 * s, pal.line);
                cy += 14.0;

                // HSL Color Mixer sub-header + B&W toggle pill.
                self.text.draw(
                    pixmap,
                    "COLOR MIXER (HSL)",
                    inner_x * s,
                    (cy + 9.0) * s,
                    FontWeight::SemiBold,
                    10.5 * s,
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
                cy += 24.0;

                // 8 circular color band swatches.
                let step = inner_w / 8.0;
                for (i, ch) in HslChannel::ALL.iter().enumerate() {
                    let sx = inner_x + (i as f32 + 0.5) * step;
                    let sy = cy + 12.0;
                    let [r, g, b] = ch.swatch_rgb();
                    let selected = state.selected_hsl == *ch;
                    let band = state.recipe.hsl.bands[ch.index()];
                    let modified =
                        band.hue != 0.0 || band.saturation != 0.0 || band.luminance != 0.0;

                    if selected {
                        stroke_circle(pixmap, sx * s, sy * s, 11.5 * s, pal.lit, 1.8 * s);
                    }
                    fill_circle(pixmap, sx * s, sy * s, 8.0 * s, Rgba8::rgb(r, g, b));
                    if modified {
                        fill_circle(pixmap, sx * s, (sy + 15.0) * s, 2.0 * s, pal.red);
                    }
                    state.hit_regions.push(HitRegion {
                        x: sx - step * 0.5,
                        y: cy,
                        w: step,
                        h: 28.0,
                        target: HitTarget::HslChannel(*ch),
                    });
                }
                cy += 42.0;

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
                cy += 18.0;
                for id in SliderId::hsl_sliders(ch) {
                    self.draw_slider(pixmap, s, pal, state, id, inner_x, cy, inner_w);
                    cy += 38.0;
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
                    ToolCategory::Effects => "M2–M3 · Vignette, Grain, Texture, Clarity, Dehaze",
                    ToolCategory::Detail => "M3 · Sharpening (Edge Mask) & Noise Reduction",
                    ToolCategory::Optics => "M4 · Chromatic Aberration & Lens Distortion",
                    ToolCategory::Masking => "M4 · Linear, Radial, Brush & Range Masks",
                    ToolCategory::Heal => "M5 · Non-destructive Heal & Clone Brush",
                    ToolCategory::Presets => "M2 · Custom Presets & Copy/Paste Settings",
                    ToolCategory::Versions => "M2 · Named Edit Snapshots & Versions",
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
                // Single restrained brand red indicator bar on active tool.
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

        let card_w = 112.0;
        let card_h = 52.0;
        let mut cx = x + 12.0;
        let cy = y + (h - card_h) * 0.5;
        for (i, item) in state.filmstrip.iter().enumerate() {
            if cx + card_w > x + w - 12.0 {
                break;
            }
            let active = state.filmstrip_index == Some(i);
            fill_rounded_rect(
                pixmap,
                cx * s,
                cy * s,
                card_w * s,
                card_h * s,
                8.0 * s,
                if active { pal.surface_2 } else { pal.surface },
            );
            stroke_rounded_rect(
                pixmap,
                cx * s,
                cy * s,
                card_w * s,
                card_h * s,
                8.0 * s,
                if active { pal.lit } else { pal.line },
                if active { 1.5 * s } else { 1.0 * s },
            );

            let short: String = item.label.chars().take(13).collect();
            self.text.draw(
                pixmap,
                &short,
                (cx + 8.0) * s,
                (cy + 22.0) * s,
                FontWeight::Medium,
                10.5 * s,
                pal.text,
            );
            let stars = "★".repeat(item.rating as usize);
            if !stars.is_empty() {
                self.text.draw(
                    pixmap,
                    &stars,
                    (cx + 8.0) * s,
                    (cy + 40.0) * s,
                    FontWeight::Regular,
                    10.0 * s,
                    pal.amber,
                );
            }
            if item.edited {
                fill_circle(
                    pixmap,
                    (cx + card_w - 10.0) * s,
                    (cy + 12.0) * s,
                    3.0 * s,
                    pal.red,
                );
            }
            state.hit_regions.push(HitRegion {
                x: cx,
                y: cy,
                w: card_w,
                h: card_h,
                target: HitTarget::FilmstripItem(i),
            });
            cx += card_w + 8.0;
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

        let mw = 380.0;
        let mh = 290.0;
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

        fill_rounded_rect(pixmap, ix * s, cy * s, 3.0 * s, 15.0 * s, 1.5 * s, pal.red);
        self.text.draw(
            pixmap,
            "Export Image",
            (ix + 10.0) * s,
            (cy + 13.0) * s,
            FontWeight::SemiBold,
            14.5 * s,
            pal.text,
        );
        cy += 34.0;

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
        let confirm_w = 150.0;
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
            "Save Export...",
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
        let mh = 430.0;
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

/// Draws the miniature split-E Enki brand icon tile.
fn draw_mini_enki_mark(pixmap: &mut PixmapMut<'_>, x: f32, y: f32, size: f32, pal: &Palette) {
    fill_rounded_rect(pixmap, x, y, size, size, size * 0.22, pal.surface);
    let sc = size / 1024.0;
    let t = Transform::from_scale(sc, sc).post_translate(x, y);
    let mut paint = Paint::default();
    paint.set_color(to_color(pal.text));
    paint.anti_alias = true;
    let stroke = Stroke {
        width: 78.0,
        line_cap: tiny_skia::LineCap::Round,
        line_join: tiny_skia::LineJoin::Round,
        ..Stroke::default()
    };
    let mut pb = PathBuilder::new();
    pb.move_to(692.0, 268.0);
    pb.line_to(332.0, 268.0);
    pb.line_to(332.0, 756.0);
    pb.line_to(692.0, 756.0);
    pb.move_to(564.0, 512.0);
    pb.line_to(648.0, 512.0);
    if let Some(path) = pb.finish() {
        pixmap.stroke_path(&path, &paint, &stroke, t, None);
    }
    let mut dpb = PathBuilder::new();
    dpb.move_to(448.0, 452.0);
    dpb.line_to(508.0, 512.0);
    dpb.line_to(448.0, 572.0);
    dpb.line_to(388.0, 512.0);
    dpb.close();
    if let Some(dpath) = dpb.finish() {
        let mut dpaint = Paint::default();
        dpaint.set_color(to_color(pal.red));
        dpaint.anti_alias = true;
        pixmap.fill_path(&dpath, &dpaint, FillRule::Winding, t, None);
    }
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
