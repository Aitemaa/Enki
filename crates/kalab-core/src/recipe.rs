//! Non-destructive photo edit recipe data model.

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

/// Geometry & framing parameters.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GeometryParams {
    pub crop: CropRect,
    /// Fine straighten angle in degrees (`-45.0..=45.0`).
    pub straighten_deg: f32,
    /// Quarter turns clockwise (`0..4`).
    pub rotate_90: u8,
    pub flip_h: bool,
    pub flip_v: bool,
}

/// Root non-destructive edit recipe for a single photograph.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EditRecipe {
    pub light: LightParams,
    pub color: ColorParams,
    pub geometry: GeometryParams,
}

impl EditRecipe {
    /// Returns `true` if all edit controls are at their neutral identity values.
    pub fn is_identity(&self) -> bool {
        *self == Self::default()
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
        recipe.geometry.rotate_90 = 5;
        recipe.clamp_in_place();
        assert_eq!(recipe.light.exposure, 5.0);
        assert_eq!(recipe.color.saturation, -100.0);
        assert_eq!(recipe.geometry.rotate_90, 1);
    }
}
