//! Exact K·A·R·E·L·I suite visual design tokens (`Palette::DARK` and `Palette::LIGHT`).

/// Straight-alpha RGBA color (`0..=255` per channel).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba8 {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Win32 `COLORREF` (`0x00BBGGRR`) for DWM caption/border/text attributes.
    pub const fn to_colorref(self) -> u32 {
        (self.r as u32) | ((self.g as u32) << 8) | ((self.b as u32) << 16)
    }
}

/// Active theme polarity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

/// Shared K·A·R·E·L·I suite corner radii and shadow metrics (logical pixels).
pub const RADIUS_FIELD: f32 = 10.0;
pub const RADIUS_SEGMENT: f32 = 15.0;
pub const RADIUS_PAD: f32 = 16.0;
pub const RADIUS_PANEL: f32 = 20.0;
pub const SHADOW_OFFSET_Y: f32 = 12.0;
pub const SHADOW_BLUR: f32 = 32.0;

/// Exact K·A·R·E·L·I suite neutral palette + single `#E8262D` brand accent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub bg: Rgba8,
    pub panel: Rgba8,
    pub surface: Rgba8,
    pub surface_2: Rgba8,
    pub line: Rgba8,
    pub line_strong: Rgba8,
    pub text: Rgba8,
    pub muted: Rgba8,
    pub faint: Rgba8,
    pub lit: Rgba8,
    pub on_lit: Rgba8,
    pub red: Rgba8,
    pub red_text: Rgba8,
    pub amber: Rgba8,
    pub focus: Rgba8,
    pub scrim: Rgba8,
    pub shadow: Rgba8,
}

impl Palette {
    pub const DARK: Self = Self {
        bg: Rgba8::rgb(0x14, 0x14, 0x14),
        panel: Rgba8::rgb(0x1B, 0x1B, 0x1B),
        surface: Rgba8::rgb(0x22, 0x22, 0x22),
        surface_2: Rgba8::rgb(0x2B, 0x2B, 0x2B),
        line: Rgba8::rgb(0x2B, 0x2B, 0x2B),
        line_strong: Rgba8::rgb(0x3D, 0x3D, 0x3D),
        text: Rgba8::rgb(0xF2, 0xF1, 0xEE),
        muted: Rgba8::rgb(0x8F, 0x8E, 0x89),
        faint: Rgba8::rgb(0x5C, 0x5B, 0x57),
        lit: Rgba8::rgb(0xF2, 0xF1, 0xEE),
        on_lit: Rgba8::rgb(0x14, 0x14, 0x14),
        red: Rgba8::rgb(0xE8, 0x26, 0x2D),
        red_text: Rgba8::rgb(0xFF, 0x4D, 0x53),
        amber: Rgba8::rgb(0xF2, 0xA9, 0x3B),
        focus: Rgba8::rgb(0xF2, 0xF1, 0xEE),
        scrim: Rgba8::rgba(0, 0, 0, 153),
        shadow: Rgba8::rgba(0, 0, 0, 160),
    };

    pub const LIGHT: Self = Self {
        bg: Rgba8::rgb(0xEF, 0xEE, 0xE9),
        panel: Rgba8::rgb(0xF8, 0xF7, 0xF4),
        surface: Rgba8::rgb(0xE4, 0xE3, 0xDE),
        surface_2: Rgba8::rgb(0xD9, 0xD8, 0xD2),
        line: Rgba8::rgb(0xD8, 0xD6, 0xCF),
        line_strong: Rgba8::rgb(0xBD, 0xBB, 0xB4),
        text: Rgba8::rgb(0x19, 0x19, 0x19),
        muted: Rgba8::rgb(0x69, 0x68, 0x63),
        faint: Rgba8::rgb(0xA3, 0xA1, 0x9A),
        lit: Rgba8::rgb(0x1E, 0x1E, 0x1E),
        on_lit: Rgba8::rgb(0xF4, 0xF3, 0xEF),
        red: Rgba8::rgb(0xE8, 0x26, 0x2D),
        red_text: Rgba8::rgb(0xC2, 0x16, 0x1C),
        amber: Rgba8::rgb(0xA8, 0x64, 0x00),
        focus: Rgba8::rgb(0x19, 0x19, 0x19),
        scrim: Rgba8::rgba(20, 20, 20, 89),
        shadow: Rgba8::rgba(0, 0, 0, 64),
    };

    pub const fn for_mode(mode: ThemeMode) -> &'static Self {
        match mode {
            ThemeMode::Dark => &Self::DARK,
            ThemeMode::Light => &Self::LIGHT,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brand_red_matches_suite_token() {
        assert_eq!(Palette::DARK.red, Rgba8::rgb(0xE8, 0x26, 0x2D));
        assert_eq!(Palette::LIGHT.red, Rgba8::rgb(0xE8, 0x26, 0x2D));
    }

    #[test]
    fn colorref_packs_bgr() {
        assert_eq!(Palette::DARK.panel.to_colorref(), 0x001B_1B1B);
        assert_eq!(Palette::DARK.red.to_colorref(), 0x002D_26E8);
    }
}
