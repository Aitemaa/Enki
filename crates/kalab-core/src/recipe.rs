//! Non-destructive photo edit recipe data model (Light, Color, 8-band HSL, LUT, Geometry).

/// Normalized crop rectangle in `[0.0, 1.0]` source-image coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CropRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Default for CropRect {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        }
    }
}

impl CropRect {
    pub fn clamped(self) -> Self {
        let w = self.w.clamp(0.05, 1.0);
        let h = self.h.clamp(0.05, 1.0);
        let x = self.x.clamp(0.0, 1.0 - w);
        let y = self.y.clamp(0.0, 1.0 - h);
        Self { x, y, w, h }
    }

    pub fn is_full(&self) -> bool {
        self.x.abs() < 1e-5
            && self.y.abs() < 1e-5
            && (self.w - 1.0).abs() < 1e-5
            && (self.h - 1.0).abs() < 1e-5
    }
}

/// Crop aspect ratio presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AspectPreset {
    #[default]
    Original,
    Free,
    Square1x1,
    Portrait4x5,
    Classic3x2,
    Wide16x9,
}

impl AspectPreset {
    pub const ALL: [Self; 6] = [
        Self::Original,
        Self::Free,
        Self::Square1x1,
        Self::Portrait4x5,
        Self::Classic3x2,
        Self::Wide16x9,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Original => "Orig",
            Self::Free => "Free",
            Self::Square1x1 => "1:1",
            Self::Portrait4x5 => "4:5",
            Self::Classic3x2 => "3:2",
            Self::Wide16x9 => "16:9",
        }
    }

    /// Target `(width / height)` ratio, or `None` for freeform.
    pub fn ratio(self, source_aspect: f32) -> Option<f32> {
        match self {
            Self::Original => Some(source_aspect.max(0.01)),
            Self::Free => None,
            Self::Square1x1 => Some(1.0),
            Self::Portrait4x5 => Some(4.0 / 5.0),
            Self::Classic3x2 => Some(3.0 / 2.0),
            Self::Wide16x9 => Some(16.0 / 9.0),
        }
    }
}

/// Global tonal parameters matching Lightroom Mobile's Light panel.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LightParams {
    /// Exposure shift in EV (`-5.0..=5.0`).
    pub exposure: f32,
    /// Midtone contrast (`-100.0..=100.0`).
    pub contrast: f32,
    /// Highlight recovery/boost (`-100.0..=100.0`).
    pub highlights: f32,
    /// Shadow lift/crush (`-100.0..=100.0`).
    pub shadows: f32,
    /// White point (`-100.0..=100.0`).
    pub whites: f32,
    /// Black point (`-100.0..=100.0`).
    pub blacks: f32,
}

/// Global color parameters matching Lightroom Mobile's Color panel.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ColorParams {
    /// Relative temperature shift (`-100.0..=100.0`).
    pub temp: f32,
    /// Green-magenta tint shift (`-100.0..=100.0`).
    pub tint: f32,
    /// Skin-protected vibrance (`-100.0..=100.0`).
    pub vibrance: f32,
    /// Perceptual saturation (`-100.0..=100.0`).
    pub saturation: f32,
}

/// Eight perceptual color bands for Lightroom-style HSL Color Mixer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum HslChannel {
    #[default]
    Red = 0,
    Orange = 1,
    Yellow = 2,
    Green = 3,
    Aqua = 4,
    Blue = 5,
    Purple = 6,
    Magenta = 7,
}

impl HslChannel {
    pub const ALL: [Self; 8] = [
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Aqua,
        Self::Blue,
        Self::Purple,
        Self::Magenta,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Red => "Red",
            Self::Orange => "Orange",
            Self::Yellow => "Yellow",
            Self::Green => "Green",
            Self::Aqua => "Aqua",
            Self::Blue => "Blue",
            Self::Purple => "Purple",
            Self::Magenta => "Magenta",
        }
    }

    /// OkLCh perceptual hue center in degrees for each band.
    pub const fn oklch_hue_deg(self) -> f32 {
        match self {
            Self::Red => 26.0,
            Self::Orange => 54.0,
            Self::Yellow => 96.0,
            Self::Green => 142.0,
            Self::Aqua => 196.0,
            Self::Blue => 256.0,
            Self::Purple => 302.0,
            Self::Magenta => 342.0,
        }
    }

    /// Display swatch RGB for UI pills.
    pub const fn swatch_rgb(self) -> [u8; 3] {
        match self {
            Self::Red => [0xE0, 0x45, 0x45],
            Self::Orange => [0xE6, 0x8A, 0x38],
            Self::Yellow => [0xDF, 0xC2, 0x42],
            Self::Green => [0x5A, 0xB8, 0x62],
            Self::Aqua => [0x42, 0xB8, 0xB8],
            Self::Blue => [0x4B, 0x82, 0xE6],
            Self::Purple => [0x92, 0x60, 0xDC],
            Self::Magenta => [0xD4, 0x52, 0xA6],
        }
    }
}

/// Per-band Hue, Saturation, and Luminance adjustments (`-100.0..=100.0`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HslBand {
    pub hue: f32,
    pub saturation: f32,
    pub luminance: f32,
}

/// 8-band HSL Color Mixer state + B&W Mix toggle.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HslParams {
    pub bands: [HslBand; 8],
    pub bw_mix: bool,
}

impl HslParams {
    pub fn is_identity(&self) -> bool {
        !self.bw_mix
            && self
                .bands
                .iter()
                .all(|b| b.hue == 0.0 && b.saturation == 0.0 && b.luminance == 0.0)
    }
}

/// Where in the pipeline a 3D `.cube` LUT is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LutPlacement {
    /// Applied early before Tone/Color sliders (Lightroom Profile style).
    Profile,
    /// Applied after Tone/Color/HSL as a finishing color grade (Look LUT style).
    #[default]
    Look,
}

/// Active 3D LUT reference & blend intensity.
#[derive(Debug, Clone, PartialEq)]
pub struct LutParams {
    pub name: Option<String>,
    pub path: Option<String>,
    /// Blend amount (`0.0..=200.0`, default `100.0`).
    pub intensity: f32,
    pub placement: LutPlacement,
}

impl Default for LutParams {
    fn default() -> Self {
        Self {
            name: None,
            path: None,
            intensity: 100.0,
            placement: LutPlacement::Look,
        }
    }
}

/// Geometry & framing parameters.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GeometryParams {
    pub crop: CropRect,
    pub aspect_preset: AspectPreset,
    /// Fine straighten angle in degrees (`-45.0..=45.0`).
    pub straighten_deg: f32,
    /// Quarter turns clockwise (`0..4`).
    pub rotate_90: u8,
    pub flip_h: bool,
    pub flip_v: bool,
}

impl GeometryParams {
    pub fn is_identity(&self) -> bool {
        self.crop.is_full()
            && self.straighten_deg.abs() < 1e-5
            && self.rotate_90.is_multiple_of(4)
            && !self.flip_h
            && !self.flip_v
    }
}

/// Root non-destructive edit recipe for a single photograph.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EditRecipe {
    pub light: LightParams,
    pub color: ColorParams,
    pub hsl: HslParams,
    pub lut: LutParams,
    pub geometry: GeometryParams,
}

impl EditRecipe {
    /// Returns `true` if all edit controls are at their neutral identity values.
    pub fn is_identity(&self) -> bool {
        self.light == LightParams::default()
            && self.color == ColorParams::default()
            && self.hsl.is_identity()
            && self.lut.name.is_none()
            && self.geometry.is_identity()
    }

    /// Clamps every parameter to its documented PRD bounds.
    pub fn clamp_in_place(&mut self) {
        self.light.exposure = self.light.exposure.clamp(-5.0, 5.0);
        self.light.contrast = self.light.contrast.clamp(-100.0, 100.0);
        self.light.highlights = self.light.highlights.clamp(-100.0, 100.0);
        self.light.shadows = self.light.shadows.clamp(-100.0, 100.0);
        self.light.whites = self.light.whites.clamp(-100.0, 100.0);
        self.light.blacks = self.light.blacks.clamp(-100.0, 100.0);
        self.color.temp = self.color.temp.clamp(-100.0, 100.0);
        self.color.tint = self.color.tint.clamp(-100.0, 100.0);
        self.color.vibrance = self.color.vibrance.clamp(-100.0, 100.0);
        self.color.saturation = self.color.saturation.clamp(-100.0, 100.0);
        for band in &mut self.hsl.bands {
            band.hue = band.hue.clamp(-100.0, 100.0);
            band.saturation = band.saturation.clamp(-100.0, 100.0);
            band.luminance = band.luminance.clamp(-100.0, 100.0);
        }
        self.lut.intensity = self.lut.intensity.clamp(0.0, 200.0);
        self.geometry.crop = self.geometry.crop.clamped();
        self.geometry.straighten_deg = self.geometry.straighten_deg.clamp(-45.0, 45.0);
        self.geometry.rotate_90 %= 4;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_recipe_is_identity() {
        let recipe = EditRecipe::default();
        assert!(recipe.is_identity());
    }

    #[test]
    fn clamp_enforces_prd_bounds() {
        let mut recipe = EditRecipe::default();
        recipe.light.exposure = 12.0;
        recipe.color.saturation = -250.0;
        recipe.hsl.bands[0].hue = 150.0;
        recipe.lut.intensity = 300.0;
        recipe.geometry.rotate_90 = 5;
        recipe.clamp_in_place();
        assert_eq!(recipe.light.exposure, 5.0);
        assert_eq!(recipe.color.saturation, -100.0);
        assert_eq!(recipe.hsl.bands[0].hue, 100.0);
        assert_eq!(recipe.lut.intensity, 200.0);
        assert_eq!(recipe.geometry.rotate_90, 1);
    }
}
