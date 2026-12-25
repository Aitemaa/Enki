//! Frame orchestration: layout, paint order, and pixel format conversion.

use enki_core::theme::Palette;
use rayon::prelude::*;
use tiny_skia::{Pixmap, PixmapMut};

use crate::paint::{Area, Ui};
use crate::panels::HEADER_H;
use crate::state::DarkroomState;
use crate::text::TextRenderer;
use crate::{FILM_ITEM_W, canvas, chrome, panels, solve_layout};

/// Draws whole frames, keeping the glyph cache and frame buffer between them.
pub struct UiRenderer {
    text: TextRenderer,
    frame: Option<Pixmap>,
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
            frame: None,
        }
    }

    /// Paints the full UI at `scale` and records hit regions in logical pixels.
    pub fn render(&mut self, pm: &mut PixmapMut<'_>, scale: f32, state: &mut DarkroomState) {
        let s = scale.max(0.5);
        let w = (pm.width() as f32 / s).round().max(1.0);
        let h = (pm.height() as f32 / s).round().max(1.0);
        let strip = state.show_filmstrip && !state.filmstrip.is_empty();
        let layout = solve_layout(w as u32, h as u32, state.show_inspector, strip);
        state.canvas_area = layout.canvas.into();
        if let Some(r) = layout.filmstrip {
            settle_strip(state, r.w as f32);
        }
        state.prepare(s);

        let mut hits = std::mem::take(&mut state.hit_regions);
        hits.clear();
        let mut ui = Ui {
            pm,
            text: &mut self.text,
            s,
            pal: Palette::for_mode(state.theme),
            hits: &mut hits,
            hovered: state.hovered,
            clip: None,
        };
        canvas::draw_canvas(&mut ui, state);
        if let Some(r) = layout.inspector {
            let area = Area::from(r);
            let used = panels::draw_body(&mut ui, state, area);
            state.inspector_overflow = (used - (area.h - HEADER_H)).max(0.0);
            if state.inspector_scroll > state.inspector_overflow {
                state.inspector_scroll = state.inspector_overflow;
                panels::draw_body(&mut ui, state, area);
            }
            panels::draw_header(&mut ui, state, area);
        }
        if let Some(r) = layout.filmstrip {
            chrome::draw_filmstrip(&mut ui, state, r.into());
        }
        chrome::draw_top_bar(&mut ui, state, w, layout.top_bar.h as f32);
        if let Some(r) = layout.tool_rail {
            chrome::draw_rail(&mut ui, state, r.into());
        }
        chrome::draw_status(&mut ui, state);
        if state.show_export_modal {
            chrome::draw_export(&mut ui, state, w, h);
        } else if state.show_shortcuts {
            chrome::draw_shortcuts(&mut ui, w, h);
        }
        state.hit_regions = hits;
    }

    /// Renders a deterministic RGBA8 frame for `--screenshot`.
    pub fn render_offscreen_rgba8(
        &mut self,
        width: u32,
        height: u32,
        scale: f32,
        state: &mut DarkroomState,
    ) -> Vec<u8> {
        let mut pixmap = Pixmap::new(width.max(1), height.max(1)).expect("valid pixmap dims");
        self.render(&mut pixmap.as_mut(), scale, state);
        pixmap.take()
    }

    /// Renders into an opaque BGRA8 buffer, the native format on Win32 and Wayland.
    pub fn render_into_bgra8(
        &mut self,
        dst: &mut [u8],
        width: u32,
        height: u32,
        scale: f32,
        state: &mut DarkroomState,
    ) {
        let mut pixmap = match self.frame.take() {
            Some(p) if (p.width(), p.height()) == (width, height) => p,
            _ => match Pixmap::new(width, height) {
                Some(p) => p,
                None => return,
            },
        };
        self.render(&mut pixmap.as_mut(), scale, state);
        let row = width as usize * 4;
        let rows = dst.par_chunks_mut(row).zip(pixmap.data().par_chunks(row));
        rows.for_each(|(d, s)| {
            for (d, s) in d
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(s.as_chunks::<4>().0)
            {
                *d = [s[2], s[1], s[0], 255];
            }
        });
        self.frame = Some(pixmap);
    }
}

fn settle_strip(state: &mut DarkroomState, width: f32) {
    let content = state.filmstrip.len() as f32 * FILM_ITEM_W + chrome::STRIP_PAD * 2.0;
    state.strip_width = width;
    state.filmstrip_overflow = (content - width).max(0.0);
    if std::mem::take(&mut state.reveal_active)
        && let Some(i) = state.filmstrip_index
    {
        let x = i as f32 * FILM_ITEM_W;
        let (lo, hi) = (
            x + FILM_ITEM_W * 2.0 + chrome::STRIP_PAD - width,
            x - FILM_ITEM_W,
        );
        state.filmstrip_scroll = state.filmstrip_scroll.clamp(lo.min(hi), hi.max(lo));
    }
    state.filmstrip_scroll = state.filmstrip_scroll.clamp(0.0, state.filmstrip_overflow);
}
