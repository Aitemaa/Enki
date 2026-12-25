//! Shared pure-Rust darkroom UI layout, state, input controller, and `tiny-skia` renderer.

mod canvas;
mod chrome;
pub mod icons;
pub mod input;
pub mod jobs;
pub mod library;
pub mod paint;
mod panels;
pub mod render;
pub mod state;
pub mod text;
pub mod tools;
mod widgets;

/// Right-hand vertical tool rail categories matching the Enki Darkroom PRD.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToolCategory {
    Auto,
    Crop,
    #[default]
    Light,
    Color,
    Lut,
    Effects,
    Detail,
    Optics,
    Masking,
    Heal,
    Presets,
    Versions,
}

impl ToolCategory {
    pub const ALL: [Self; 12] = [
        Self::Auto,
        Self::Crop,
        Self::Light,
        Self::Color,
        Self::Lut,
        Self::Effects,
        Self::Detail,
        Self::Optics,
        Self::Masking,
        Self::Heal,
        Self::Presets,
        Self::Versions,
    ];
}

/// Logical pixel rectangle `(x, y, width, height)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// Computed desktop darkroom layout regions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkspaceLayout {
    pub top_bar: Rect,
    pub canvas: Rect,
    pub inspector: Option<Rect>,
    pub tool_rail: Option<Rect>,
    pub filmstrip: Option<Rect>,
}

pub const TOP_BAR_HEIGHT: u32 = 38;
pub const INSPECTOR_WIDTH: u32 = 312;
pub const TOOL_RAIL_WIDTH: u32 = 44;
pub const FILMSTRIP_HEIGHT: u32 = 76;
/// Horizontal distance between filmstrip photos.
pub const FILM_ITEM_W: f32 = 118.0;

/// Solves the responsive desktop workspace layout for a window of `(width, height)`.
pub fn solve_layout(
    width: u32,
    height: u32,
    show_inspector: bool,
    show_filmstrip: bool,
) -> WorkspaceLayout {
    let top_h = TOP_BAR_HEIGHT.min(height);
    let filmstrip_h = if show_filmstrip && height > top_h + FILMSTRIP_HEIGHT {
        FILMSTRIP_HEIGHT
    } else {
        0
    };
    let mid_h = height.saturating_sub(top_h + filmstrip_h);

    let (inspector_w, rail_w) = if show_inspector && width > INSPECTOR_WIDTH + TOOL_RAIL_WIDTH + 240
    {
        (INSPECTOR_WIDTH, TOOL_RAIL_WIDTH)
    } else {
        (0, 0)
    };
    let canvas_w = width.saturating_sub(inspector_w + rail_w);

    WorkspaceLayout {
        top_bar: Rect {
            x: 0,
            y: 0,
            w: width,
            h: top_h,
        },
        canvas: Rect {
            x: 0,
            y: top_h,
            w: canvas_w,
            h: mid_h,
        },
        inspector: (inspector_w > 0).then_some(Rect {
            x: canvas_w,
            y: top_h,
            w: inspector_w,
            h: mid_h,
        }),
        tool_rail: (rail_w > 0).then_some(Rect {
            x: canvas_w + inspector_w,
            y: top_h,
            w: rail_w,
            h: mid_h,
        }),
        filmstrip: (filmstrip_h > 0).then_some(Rect {
            x: 0,
            y: top_h + mid_h,
            w: width,
            h: filmstrip_h,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use enki_core::theme::ThemeMode;
    use render::UiRenderer;
    use state::DarkroomState;

    #[test]
    fn layout_allocates_canvas_inspector_rail_and_filmstrip() {
        let layout = solve_layout(1440, 900, true, true);
        assert_eq!(layout.top_bar.h, TOP_BAR_HEIGHT);
        assert_eq!(layout.canvas.w, 1440 - INSPECTOR_WIDTH - TOOL_RAIL_WIDTH);
        assert_eq!(layout.canvas.h, 900 - TOP_BAR_HEIGHT - FILMSTRIP_HEIGHT);
        assert!(layout.inspector.is_some());
        assert!(layout.tool_rail.is_some());
        assert!(layout.filmstrip.is_some());
    }

    #[test]
    fn tab_and_f_toggles_give_full_canvas() {
        let layout = solve_layout(1440, 900, false, false);
        assert_eq!(layout.canvas.w, 1440);
        assert_eq!(layout.canvas.h, 900 - TOP_BAR_HEIGHT);
        assert!(layout.inspector.is_none());
        assert!(layout.filmstrip.is_none());
    }

    #[test]
    fn offscreen_renderer_produces_non_empty_dark_and_light_frames() {
        let mut renderer = UiRenderer::new();
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let mut state = DarkroomState::new(mode);
            state.open_demo(320, 200);
            let buf = renderer.render_offscreen_rgba8(640, 400, 1.0, &mut state);
            assert_eq!(buf.len(), 640 * 400 * 4);
            assert!(!state.hit_regions.is_empty());
        }
    }

    #[test]
    fn window_title_uses_full_name_when_empty_and_short_enki_when_open() {
        let mut state = DarkroomState::new(ThemeMode::Dark);
        assert_eq!(state.window_title(), "Enki Darkroom");
        state.open_demo(320, 200);
        assert_eq!(state.window_title(), "Alpine_Sunset_35mm.png — Enki");
    }
}
