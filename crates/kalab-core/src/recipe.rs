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

/// One wheel in Kalab's Lightroom-style 3-Way + Global Color Grading panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GradingWheelKind {
    #[default]
    Shadows,
    Midtones,
    Highlights,
    Global,
}

impl GradingWheelKind {
    pub const THREE_WAY: [Self; 3] = [Self::Shadows, Self::Midtones, Self::Highlights];
    pub const ALL: [Self; 4] = [
        Self::Shadows,
        Self::Midtones,
        Self::Highlights,
        Self::Global,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Shadows => "Shadows",
            Self::Midtones => "Midtones",
            Self::Highlights => "Highlights",
            Self::Global => "Global",
        }
    }
}

/// Hue (`0..360°`), Saturation (`0..100`), and Luminance (`-100..100`) for one grading wheel.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ColorWheel {
    pub hue: f32,
    pub sat: f32,
    pub lum: f32,
}

impl ColorWheel {
    pub const fn new(hue: f32, sat: f32, lum: f32) -> Self {
        Self { hue, sat, lum }
    }

    pub fn is_identity(&self) -> bool {
        self.sat.abs() < 1e-4 && self.lum.abs() < 1e-4
    }

    pub fn clamp_in_place(&mut self) {
        self.hue = self.hue.rem_euclid(360.0);
        self.sat = self.sat.clamp(0.0, 100.0);
        self.lum = self.lum.clamp(-100.0, 100.0);
    }
}

/// 3-Way + Global Color Grading parameters (Lightroom Mobile / Classic parity).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorGradingParams {
    pub shadows: ColorWheel,
    pub midtones: ColorWheel,
    pub highlights: ColorWheel,
    pub global: ColorWheel,
    /// Overlap smoothness between tonal zones (`0.0..=100.0`, default `50.0`).
    pub blending: f32,
    /// Shifts tonal split toward shadows (`-100`) or highlights (`+100`, default `0.0`).
    pub balance: f32,
}

impl Default for ColorGradingParams {
    fn default() -> Self {
        Self {
            shadows: ColorWheel::default(),
            midtones: ColorWheel::default(),
            highlights: ColorWheel::default(),
            global: ColorWheel::default(),
            blending: 50.0,
            balance: 0.0,
        }
    }
}

impl ColorGradingParams {
    pub fn wheel(&self, kind: GradingWheelKind) -> ColorWheel {
        match kind {
            GradingWheelKind::Shadows => self.shadows,
            GradingWheelKind::Midtones => self.midtones,
            GradingWheelKind::Highlights => self.highlights,
            GradingWheelKind::Global => self.global,
        }
    }

    pub fn wheel_mut(&mut self, kind: GradingWheelKind) -> &mut ColorWheel {
        match kind {
            GradingWheelKind::Shadows => &mut self.shadows,
            GradingWheelKind::Midtones => &mut self.midtones,
            GradingWheelKind::Highlights => &mut self.highlights,
            GradingWheelKind::Global => &mut self.global,
        }
    }

    pub fn is_identity(&self) -> bool {
        self.shadows.is_identity()
            && self.midtones.is_identity()
            && self.highlights.is_identity()
            && self.global.is_identity()
    }

    pub fn clamp_in_place(&mut self) {
        self.shadows.clamp_in_place();
        self.midtones.clamp_in_place();
        self.highlights.clamp_in_place();
        self.global.clamp_in_place();
        self.blending = self.blending.clamp(0.0, 100.0);
        self.balance = self.balance.clamp(-100.0, 100.0);
    }
}

/// Finishing effects: Post-crop Vignette and procedural Film Grain.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EffectsParams {
    /// Post-crop vignette strength (`-100.0..=100.0`, negative darkens corners).
    pub vignette_amount: f32,
    /// Distance from center where vignette begins (`0.0..=100.0`, default `50.0`).
    pub vignette_midpoint: f32,
    /// Shape from rounded rectangle (`-100`) to circle (`0`) to oval (`+100`).
    pub vignette_roundness: f32,
    /// Falloff softness (`0.0..=100.0`, default `50.0`).
    pub vignette_feather: f32,
    /// Protects bright highlights from darkening (`0.0..=100.0`, default `0.0`).
    pub vignette_highlights: f32,
    /// Film grain amount (`0.0..=100.0`, default `0.0`).
    pub grain_amount: f32,
    /// Grain particle scale (`0.0..=100.0`, default `25.0`).
    pub grain_size: f32,
    /// Grain organic clump irregularity (`0.0..=100.0`, default `50.0`).
    pub grain_roughness: f32,
}

impl Default for EffectsParams {
    fn default() -> Self {
        Self {
            vignette_amount: 0.0,
            vignette_midpoint: 50.0,
            vignette_roundness: 0.0,
            vignette_feather: 50.0,
            vignette_highlights: 0.0,
            grain_amount: 0.0,
            grain_size: 25.0,
            grain_roughness: 50.0,
        }
    }
}

impl EffectsParams {
    pub fn has_vignette(&self) -> bool {
        self.vignette_amount.abs() > 1e-4
    }

    pub fn has_grain(&self) -> bool {
        self.grain_amount > 1e-4
    }

    pub fn is_identity(&self) -> bool {
        !self.has_vignette() && !self.has_grain()
    }

    pub fn clamp_in_place(&mut self) {
        self.vignette_amount = self.vignette_amount.clamp(-100.0, 100.0);
        self.vignette_midpoint = self.vignette_midpoint.clamp(0.0, 100.0);
        self.vignette_roundness = self.vignette_roundness.clamp(-100.0, 100.0);
        self.vignette_feather = self.vignette_feather.clamp(0.0, 100.0);
        self.vignette_highlights = self.vignette_highlights.clamp(0.0, 100.0);
        self.grain_amount = self.grain_amount.clamp(0.0, 100.0);
        self.grain_size = self.grain_size.clamp(0.0, 100.0);
        self.grain_roughness = self.grain_roughness.clamp(0.0, 100.0);
    }
}

/// Selective categories included when copying/pasting edits or applying presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyMask {
    pub light: bool,
    pub curves: bool,
    pub color: bool,
    pub hsl: bool,
    pub grading: bool,
    pub lut: bool,
    pub effects: bool,
    pub geometry: bool,
}

impl Default for CopyMask {
    fn default() -> Self {
        // By default copy all tonal/color/effect edits, excluding photo-specific crop/geometry.
        Self {
            light: true,
            curves: true,
            color: true,
            hsl: true,
            grading: true,
            lut: true,
            effects: true,
            geometry: false,
        }
    }
}

/// A named snapshot of an `EditRecipe` saved per photograph (M2 Versions panel).
#[derive(Debug, Clone, PartialEq)]
pub struct NamedVersion {
    pub name: String,
    pub created_unix: u64,
    pub recipe: EditRecipe,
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
    pub curves: crate::curve::ToneCurveParams,
    pub color: ColorParams,
    pub hsl: HslParams,
    pub grading: ColorGradingParams,
    pub lut: LutParams,
    pub effects: EffectsParams,
    pub geometry: GeometryParams,
}

impl EditRecipe {
    /// Returns `true` if all edit controls are at their neutral identity values.
    pub fn is_identity(&self) -> bool {
        self.light == LightParams::default()
            && self.curves.is_identity()
            && self.color == ColorParams::default()
            && self.hsl.is_identity()
            && self.grading.is_identity()
            && self.lut.name.is_none()
            && self.effects.is_identity()
            && self.geometry.is_identity()
    }

    /// Selectively copies categories enabled in `mask` from `source` into `self`.
    pub fn apply_from(&mut self, source: &EditRecipe, mask: CopyMask) {
        if mask.light {
            self.light = source.light;
        }
        if mask.curves {
            self.curves = source.curves.clone();
        }
        if mask.color {
            self.color = source.color;
        }
        if mask.hsl {
            self.hsl = source.hsl;
        }
        if mask.grading {
            self.grading = source.grading;
        }
        if mask.lut {
            self.lut = source.lut.clone();
        }
        if mask.effects {
            self.effects = source.effects;
        }
        if mask.geometry {
            self.geometry = source.geometry;
        }
        self.clamp_in_place();
    }

    /// Concise human-readable summary of modified sections (used in Versions & Presets UI).
    pub fn modified_summary(&self) -> String {
        let mut parts = Vec::new();
        if self.light != LightParams::default() {
            parts.push("Light");
        }
        if !self.curves.is_identity() {
            parts.push("Curve");
        }
        if self.color != ColorParams::default() {
            parts.push("Color");
        }
        if !self.hsl.is_identity() {
            parts.push("HSL");
        }
        if !self.grading.is_identity() {
            parts.push("Grade");
        }
        if self.lut.name.is_some() {
            parts.push("LUT");
        }
        if !self.effects.is_identity() {
            parts.push("FX");
        }
        if !self.geometry.is_identity() {
            parts.push("Crop");
        }
        if parts.is_empty() {
            "Original".to_string()
        } else {
            parts.join(" · ")
        }
    }

    /// Clamps every parameter to its documented PRD bounds.
    pub fn clamp_in_place(&mut self) {
        self.light.exposure = self.light.exposure.clamp(-5.0, 5.0);
        self.light.contrast = self.light.contrast.clamp(-100.0, 100.0);
        self.light.highlights = self.light.highlights.clamp(-100.0, 100.0);
        self.light.shadows = self.light.shadows.clamp(-100.0, 100.0);
        self.light.whites = self.light.whites.clamp(-100.0, 100.0);
        self.light.blacks = self.light.blacks.clamp(-100.0, 100.0);
        self.curves.clamp_in_place();
        self.color.temp = self.color.temp.clamp(-100.0, 100.0);
        self.color.tint = self.color.tint.clamp(-100.0, 100.0);
        self.color.vibrance = self.color.vibrance.clamp(-100.0, 100.0);
        self.color.saturation = self.color.saturation.clamp(-100.0, 100.0);
        for band in &mut self.hsl.bands {
            band.hue = band.hue.clamp(-100.0, 100.0);
            band.saturation = band.saturation.clamp(-100.0, 100.0);
            band.luminance = band.luminance.clamp(-100.0, 100.0);
        }
        self.grading.clamp_in_place();
        self.lut.intensity = self.lut.intensity.clamp(0.0, 200.0);
        self.effects.clamp_in_place();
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
        recipe.grading.shadows = ColorWheel::new(400.0, 150.0, -200.0);
        recipe.effects.vignette_amount = -150.0;
        recipe.effects.grain_amount = 140.0;
        recipe.lut.intensity = 300.0;
        recipe.geometry.rotate_90 = 5;
        recipe.clamp_in_place();
        assert_eq!(recipe.light.exposure, 5.0);
        assert_eq!(recipe.color.saturation, -100.0);
        assert_eq!(recipe.hsl.bands[0].hue, 100.0);
        assert!((recipe.grading.shadows.hue - 40.0).abs() < 1e-4);
        assert_eq!(recipe.grading.shadows.sat, 100.0);
        assert_eq!(recipe.grading.shadows.lum, -100.0);
        assert_eq!(recipe.effects.vignette_amount, -100.0);
        assert_eq!(recipe.effects.grain_amount, 100.0);
        assert_eq!(recipe.lut.intensity, 200.0);
        assert_eq!(recipe.geometry.rotate_90, 1);
    }

    #[test]
    fn selective_copy_mask_preserves_unselected_categories() {
        let mut src = EditRecipe::default();
        src.light.exposure = 1.0;
        src.effects.vignette_amount = -40.0;
        src.geometry.rotate_90 = 1;

        let mut dst = EditRecipe::default();
        dst.geometry.rotate_90 = 2;

        let mask = CopyMask::default(); // geometry = false
        dst.apply_from(&src, mask);
        assert_eq!(dst.light.exposure, 1.0);
        assert_eq!(dst.effects.vignette_amount, -40.0);
        assert_eq!(dst.geometry.rotate_90, 2);
    }
}
