//! The brushes' settings as the tools keep them, each in its own table.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use wce_tile_editor::tile_document::BrushSettings;

/// A tool's settings that keep its brushes.
pub trait BrushTable: Serialize + DeserializeOwned + Default {
    /// The table's name.
    const ID: &'static str;

    /// The last curve and image of any brush: where a brush first starts from.
    fn curve(&mut self) -> &mut BrushCurve;
    fn image(&mut self) -> &mut ImageBrush;

    /// Each brush's own settings as last used, by its name.
    fn brushes(&mut self) -> &mut BTreeMap<String, SavedBrush>;
}

/// The brushes' falloff curve: whether it replaces the falloff slider, and its points (distance from the centre, weight; both 0..1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrushCurve {
    pub on: bool,
    pub points: Vec<[f32; 2]>,
}

impl Default for BrushCurve {
    fn default() -> Self {
        Self { on: false, points: wce_tile::falloff::FalloffCurve::default().points }
    }
}

/// The image brush (`image`): on or off, its picture, its turn in degrees, or a turn at random at every step.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageBrush {
    pub on: bool,
    pub path: String,
    pub angle: f32,
    pub random_angle: bool,
}

/// A terrain brush's settings as kept (`brushes`): `BrushSettings`' numbers, its falloff curve and its image brush.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedBrush {
    pub radius_m: f32,
    pub strength: f32,
    pub falloff: f32,
    pub flatten_height: f32,
    pub opacity: f32,
    pub smooth_strength: f32,
    pub noise_scale_m: f32,
    pub stamp_height_m: f32,
    pub terrace_step_m: f32,
    pub terrace_sharpness: f32,
    pub pinch_crease: f32,
    pub curve: BrushCurve,
    pub image: ImageBrush,
}

impl Default for SavedBrush {
    fn default() -> Self {
        Self::of(&BrushSettings::default(), &BrushCurve::default(), &ImageBrush::default())
    }
}

impl SavedBrush {
    pub fn of(b: &BrushSettings, curve: &BrushCurve, image: &ImageBrush) -> Self {
        Self {
            radius_m: b.radius_m,
            strength: b.strength,
            falloff: b.falloff,
            flatten_height: b.flatten_height,
            opacity: b.opacity,
            smooth_strength: b.smooth_strength,
            noise_scale_m: b.noise_scale_m,
            stamp_height_m: b.stamp_height_m,
            terrace_step_m: b.terrace_step_m,
            terrace_sharpness: b.terrace_sharpness,
            pinch_crease: b.pinch_crease,
            curve: curve.clone(),
            image: image.clone(),
        }
    }

    /// Its numbers as a stroke takes them (without the curve's table and the picture).
    pub fn settings(&self) -> BrushSettings {
        BrushSettings {
            radius_m: self.radius_m,
            strength: self.strength,
            falloff: self.falloff,
            flatten_height: self.flatten_height,
            opacity: self.opacity,
            smooth_strength: self.smooth_strength,
            noise_scale_m: self.noise_scale_m,
            stamp_height_m: self.stamp_height_m,
            terrace_step_m: self.terrace_step_m,
            terrace_sharpness: self.terrace_sharpness,
            pinch_crease: self.pinch_crease,
            image_angle: self.image.angle,
            ..BrushSettings::default()
        }
    }
}
