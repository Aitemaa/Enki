//! Lucide-style 24x24 stroked vector icons rendered crisply at any DPI with `tiny-skia`.

use enki_core::theme::Rgba8;
use tiny_skia::{Color, LineCap, LineJoin, Paint, Path, PathBuilder, PixmapMut, Stroke, Transform};

/// Crisp stroked vector icons used across Enki's top bar, tool rail, and inspector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Auto,
    Crop,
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
    Undo,
    Redo,
    BeforeAfter,
    SplitWipe,
    Clipping,
    Export,
    FolderOpen,
    RotateCcw,
    RotateCw,
    FlipH,
    FlipV,
    Help,
    Eye,
    EyeOff,
    Dropper,
    Target,
    Invert,
    Mat,
    Linear,
    Radial,
    Brush,
    Luma,
    Palette,
    Lock,
}

/// Draws a 24-grid icon centered in `(x, y, size, size)` physical pixels.
pub fn draw_icon(
    pixmap: &mut PixmapMut<'_>,
    icon: Icon,
    x: f32,
    y: f32,
    size: f32,
    color: Rgba8,
    stroke_px: f32,
) {
    let scale = size / 24.0;
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(color.r, color.g, color.b, color.a));
    paint.anti_alias = true;

    let stroke = Stroke {
        width: stroke_px.max(1.2),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };

    let transform = Transform::from_scale(scale, scale).post_translate(x, y);
    if let Some(path) = build_icon_path(icon) {
        pixmap.stroke_path(&path, &paint, &stroke, transform, None);
    }
}

fn build_icon_path(icon: Icon) -> Option<Path> {
    let mut pb = PathBuilder::new();
    match icon {
        Icon::Auto => {
            // 4-point magic sparkle star + small accent star.
            pb.move_to(12.0, 3.0);
            pb.line_to(14.0, 10.0);
            pb.line_to(21.0, 12.0);
            pb.line_to(14.0, 14.0);
            pb.line_to(12.0, 21.0);
            pb.line_to(10.0, 14.0);
            pb.line_to(3.0, 12.0);
            pb.line_to(10.0, 10.0);
            pb.close();
        }
        Icon::Crop => {
            pb.move_to(6.0, 2.0);
            pb.line_to(6.0, 16.0);
            pb.line_to(22.0, 16.0);
            pb.move_to(2.0, 6.0);
            pb.line_to(18.0, 6.0);
            pb.line_to(18.0, 22.0);
        }
        Icon::Light => {
            // Sun circle + 8 rays.
            pb.push_circle(12.0, 12.0, 4.0);
            for (x1, y1, x2, y2) in [
                (12.0, 2.5, 12.0, 4.8),
                (12.0, 19.2, 12.0, 21.5),
                (2.5, 12.0, 4.8, 12.0),
                (19.2, 12.0, 21.5, 12.0),
                (5.3, 5.3, 6.9, 6.9),
                (17.1, 17.1, 18.7, 18.7),
                (18.7, 5.3, 17.1, 6.9),
                (6.9, 17.1, 5.3, 18.7),
            ] {
                pb.move_to(x1, y1);
                pb.line_to(x2, y2);
            }
        }
        Icon::Color => {
            // Three overlapping color rings (RGB triad).
            pb.push_circle(12.0, 8.2, 4.4);
            pb.push_circle(8.4, 14.6, 4.4);
            pb.push_circle(15.6, 14.6, 4.4);
        }
        Icon::Lut => {
            // Isometric 3D LUT cube.
            pb.move_to(12.0, 3.0);
            pb.line_to(20.0, 7.5);
            pb.line_to(20.0, 16.5);
            pb.line_to(12.0, 21.0);
            pb.line_to(4.0, 16.5);
            pb.line_to(4.0, 7.5);
            pb.close();
            pb.move_to(12.0, 12.0);
            pb.line_to(20.0, 7.5);
            pb.move_to(12.0, 12.0);
            pb.line_to(4.0, 7.5);
            pb.move_to(12.0, 12.0);
            pb.line_to(12.0, 21.0);
        }
        Icon::Effects => {
            // Half-filled contrast / vignette frame.
            pb.push_circle(12.0, 12.0, 8.5);
            pb.move_to(12.0, 3.5);
            pb.line_to(12.0, 20.5);
            pb.move_to(12.0, 8.0);
            pb.line_to(18.5, 8.0);
            pb.move_to(12.0, 12.0);
            pb.line_to(20.3, 12.0);
            pb.move_to(12.0, 16.0);
            pb.line_to(18.5, 16.0);
        }
        Icon::Detail => {
            // Sharpness triangle.
            pb.move_to(12.0, 4.0);
            pb.line_to(20.5, 19.0);
            pb.line_to(3.5, 19.0);
            pb.close();
        }
        Icon::Optics => {
            // Lens barrel + inner aperture circle.
            pb.push_circle(12.0, 12.0, 8.5);
            pb.push_circle(12.0, 12.0, 3.5);
        }
        Icon::Masking => {
            // Dotted circle mask inside rounded frame.
            pb.move_to(4.5, 4.5);
            pb.line_to(19.5, 4.5);
            pb.line_to(19.5, 19.5);
            pb.line_to(4.5, 19.5);
            pb.close();
            pb.push_circle(12.0, 12.0, 4.2);
        }
        Icon::Heal => {
            // Bandage / spot-heal pill.
            pb.move_to(5.5, 14.5);
            pb.line_to(14.5, 5.5);
            pb.line_to(18.5, 9.5);
            pb.line_to(9.5, 18.5);
            pb.close();
            pb.move_to(10.0, 10.0);
            pb.line_to(14.0, 14.0);
        }
        Icon::Presets => {
            // 3 horizontal slider bars.
            pb.move_to(4.0, 6.0);
            pb.line_to(20.0, 6.0);
            pb.move_to(4.0, 12.0);
            pb.line_to(20.0, 12.0);
            pb.move_to(4.0, 18.0);
            pb.line_to(20.0, 18.0);
            pb.push_circle(9.0, 6.0, 1.8);
            pb.push_circle(15.0, 12.0, 1.8);
            pb.push_circle(10.5, 18.0, 1.8);
        }
        Icon::Versions => {
            // Stacked layers / history clock.
            pb.move_to(12.0, 4.0);
            pb.line_to(20.0, 8.5);
            pb.line_to(12.0, 13.0);
            pb.line_to(4.0, 8.5);
            pb.close();
            pb.move_to(4.0, 13.0);
            pb.line_to(12.0, 17.5);
            pb.line_to(20.0, 13.0);
            pb.move_to(4.0, 17.0);
            pb.line_to(12.0, 21.0);
            pb.line_to(20.0, 17.0);
        }
        Icon::Undo => {
            pb.move_to(9.0, 7.0);
            pb.line_to(4.0, 11.5);
            pb.line_to(9.0, 16.0);
            pb.move_to(4.5, 11.5);
            pb.line_to(15.5, 11.5);
            pb.quad_to(20.0, 11.5, 20.0, 16.0);
            pb.quad_to(20.0, 19.5, 15.5, 19.5);
        }
        Icon::Redo => {
            pb.move_to(15.0, 7.0);
            pb.line_to(20.0, 11.5);
            pb.line_to(15.0, 16.0);
            pb.move_to(19.5, 11.5);
            pb.line_to(8.5, 11.5);
            pb.quad_to(4.0, 11.5, 4.0, 16.0);
            pb.quad_to(4.0, 19.5, 8.5, 19.5);
        }
        Icon::BeforeAfter => {
            pb.move_to(3.0, 12.0);
            pb.quad_to(12.0, 4.5, 21.0, 12.0);
            pb.quad_to(12.0, 19.5, 3.0, 12.0);
            pb.push_circle(12.0, 12.0, 2.8);
        }
        Icon::SplitWipe => {
            pb.move_to(4.0, 5.0);
            pb.line_to(20.0, 5.0);
            pb.line_to(20.0, 19.0);
            pb.line_to(4.0, 19.0);
            pb.close();
            pb.move_to(12.0, 2.5);
            pb.line_to(12.0, 21.5);
        }
        Icon::Clipping => {
            pb.move_to(12.0, 4.0);
            pb.line_to(20.5, 19.5);
            pb.line_to(3.5, 19.5);
            pb.close();
            pb.move_to(12.0, 10.0);
            pb.line_to(12.0, 14.2);
            pb.move_to(12.0, 16.8);
            pb.line_to(12.0, 17.2);
        }
        Icon::Export => {
            pb.move_to(12.0, 4.0);
            pb.line_to(12.0, 15.0);
            pb.move_to(7.5, 9.0);
            pb.line_to(12.0, 4.0);
            pb.line_to(16.5, 9.0);
            pb.move_to(4.5, 16.5);
            pb.line_to(4.5, 19.5);
            pb.line_to(19.5, 19.5);
            pb.line_to(19.5, 16.5);
        }
        Icon::FolderOpen => {
            pb.move_to(3.5, 6.5);
            pb.line_to(9.5, 6.5);
            pb.line_to(11.5, 9.0);
            pb.line_to(20.5, 9.0);
            pb.line_to(20.5, 18.5);
            pb.line_to(3.5, 18.5);
            pb.close();
        }
        Icon::RotateCcw => {
            pb.move_to(7.0, 6.5);
            pb.line_to(3.5, 10.0);
            pb.line_to(7.0, 13.5);
            pb.move_to(4.5, 10.0);
            pb.quad_to(12.0, 4.0, 18.5, 9.5);
            pb.quad_to(21.0, 16.5, 13.5, 19.5);
        }
        Icon::RotateCw => {
            pb.move_to(17.0, 6.5);
            pb.line_to(20.5, 10.0);
            pb.line_to(17.0, 13.5);
            pb.move_to(19.5, 10.0);
            pb.quad_to(12.0, 4.0, 5.5, 9.5);
            pb.quad_to(3.0, 16.5, 10.5, 19.5);
        }
        Icon::FlipH => {
            pb.move_to(12.0, 4.0);
            pb.line_to(12.0, 20.0);
            pb.move_to(8.5, 7.0);
            pb.line_to(4.0, 12.0);
            pb.line_to(8.5, 17.0);
            pb.close();
            pb.move_to(15.5, 7.0);
            pb.line_to(20.0, 12.0);
            pb.line_to(15.5, 17.0);
            pb.close();
        }
        Icon::FlipV => {
            pb.move_to(4.0, 12.0);
            pb.line_to(20.0, 12.0);
            pb.move_to(7.0, 8.5);
            pb.line_to(12.0, 4.0);
            pb.line_to(17.0, 8.5);
            pb.close();
            pb.move_to(7.0, 15.5);
            pb.line_to(12.0, 20.0);
            pb.line_to(17.0, 15.5);
            pb.close();
        }
        Icon::Eye | Icon::EyeOff => {
            pb.move_to(2.5, 12.0);
            pb.quad_to(12.0, 3.5, 21.5, 12.0);
            pb.quad_to(12.0, 20.5, 2.5, 12.0);
            pb.close();
            pb.push_circle(12.0, 12.0, 2.8);
            if icon == Icon::EyeOff {
                pb.move_to(4.0, 20.0);
                pb.line_to(20.0, 4.0);
            }
        }
        Icon::Dropper => {
            pb.move_to(4.0, 20.0);
            pb.line_to(5.0, 16.0);
            pb.line_to(13.0, 8.0);
            pb.line_to(16.0, 11.0);
            pb.line_to(8.0, 19.0);
            pb.close();
            pb.move_to(12.0, 6.5);
            pb.line_to(17.5, 12.0);
            pb.move_to(14.8, 9.2);
            pb.quad_to(17.0, 3.0, 20.0, 4.5);
            pb.quad_to(21.0, 7.0, 14.8, 9.2);
        }
        Icon::Target => {
            pb.push_circle(12.0, 12.0, 6.0);
            pb.push_circle(12.0, 12.0, 1.0);
            for (x0, y0, x1, y1) in [
                (12.0, 2.5, 12.0, 6.0),
                (12.0, 18.0, 12.0, 21.5),
                (2.5, 12.0, 6.0, 12.0),
                (18.0, 12.0, 21.5, 12.0),
            ] {
                pb.move_to(x0, y0);
                pb.line_to(x1, y1);
            }
        }
        Icon::Invert => {
            pb.push_circle(12.0, 12.0, 8.0);
            pb.move_to(12.0, 4.0);
            pb.line_to(12.0, 20.0);
            for (y, x) in [(7.5, 18.6), (10.5, 19.9), (13.5, 19.9), (16.5, 18.6)] {
                pb.move_to(12.0, y);
                pb.line_to(x, y);
            }
        }
        Icon::Mat => {
            pb.move_to(3.5, 4.5);
            pb.line_to(20.5, 4.5);
            pb.line_to(20.5, 19.5);
            pb.line_to(3.5, 19.5);
            pb.close();
            pb.move_to(8.0, 9.0);
            pb.line_to(16.0, 9.0);
            pb.line_to(16.0, 15.0);
            pb.line_to(8.0, 15.0);
            pb.close();
        }
        Icon::Linear => {
            for (y, x) in [(5.0, 3.5), (12.0, 6.0), (19.0, 9.0)] {
                pb.move_to(x, y);
                pb.line_to(24.0 - x, y);
            }
        }
        Icon::Radial => {
            pb.push_circle(12.0, 12.0, 8.5);
            pb.push_circle(12.0, 12.0, 3.8);
        }
        Icon::Brush => {
            pb.move_to(20.0, 4.0);
            pb.line_to(11.0, 13.0);
            pb.move_to(9.5, 12.5);
            pb.quad_to(13.5, 15.5, 9.5, 19.0);
            pb.quad_to(6.5, 21.0, 3.5, 19.5);
            pb.quad_to(6.5, 17.5, 6.0, 15.0);
            pb.quad_to(7.0, 12.0, 9.5, 12.5);
        }
        Icon::Luma => {
            pb.push_circle(12.0, 12.0, 4.0);
            pb.move_to(3.5, 19.5);
            pb.line_to(20.5, 19.5);
            pb.move_to(3.5, 4.5);
            pb.line_to(20.5, 4.5);
        }
        Icon::Palette => {
            pb.push_circle(12.0, 12.0, 8.5);
            pb.push_circle(9.0, 9.0, 1.2);
            pb.push_circle(15.0, 9.0, 1.2);
            pb.push_circle(12.0, 15.5, 1.2);
        }
        Icon::Lock => {
            pb.move_to(5.5, 11.0);
            pb.line_to(18.5, 11.0);
            pb.line_to(18.5, 20.0);
            pb.line_to(5.5, 20.0);
            pb.close();
            pb.move_to(8.5, 11.0);
            pb.line_to(8.5, 7.5);
            pb.quad_to(8.5, 4.0, 12.0, 4.0);
            pb.quad_to(15.5, 4.0, 15.5, 7.5);
            pb.line_to(15.5, 11.0);
        }
        Icon::Help => {
            pb.push_circle(12.0, 12.0, 9.0);
            pb.move_to(9.5, 9.5);
            pb.quad_to(12.0, 6.5, 14.5, 9.5);
            pb.quad_to(14.5, 12.0, 12.0, 13.2);
            pb.move_to(12.0, 16.5);
            pb.line_to(12.0, 17.0);
        }
    }
    pb.finish()
}
