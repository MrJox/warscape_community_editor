//! A building `.cs2`: its models, collapses, logic file, zones and database rows (docs/re/bob_assets.md, "Buildings").

pub mod clip;
pub mod logic;
pub mod parts;
pub mod platforms;
pub mod rows;

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wce_formats::building_lines::{write_docking_lines, write_ef_lines};
use wce_formats::cas2::Cas2File;

use crate::geometry::IDENTITY;
use crate::model::{self, Materials, Model, Part};
use crate::names;
use crate::problem::Problem;
use crate::rules::Values;
use crate::settings::Purpose;
use crate::wanted::Stored;

/// The game's folder of the buildings.
pub const FOLDER: &str = "rigidmodels/buildings";

/// What a building is in battle (the game's table `battlefield_building_categories`).
pub const CATEGORIES: [&str; 9] =
    ["generic", "incidental", "fort_wall", "unbreachable_fort_wall", "fort_tower", "gate", "bridge", "ground_platform", "vaultable"];

/// How far each level of detail is drawn, by its number.
pub const DISTANCES: [f32; 5] = [100.0, 200.0, 400.0, 500.0, 1000.0];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BuildingSettings {
    /// One of [`CATEGORIES`].
    pub category: String,

    /// What it sounds like when hit: a material of the game's table `audio_materials_enums`.
    pub sound: String,
    pub hit_points: i32,

    /// The game's folder for its textures.
    pub textures: String,
    #[serde(default = "yes")]
    pub can_burn: bool,

    /// Metres between the places that can burn.
    #[serde(default = "nine")]
    pub fire_spacing: f32,

    /// Frames a second of its collapses.
    #[serde(default = "twenty")]
    pub fps: f32,
    #[serde(default = "yes")]
    pub collision_3d: bool,
    #[serde(default)]
    pub joiner: bool,
    #[serde(default)]
    pub auxiliary: bool,

    /// What it shoots with: a key of the game's table `gun_types`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gun_type: Option<String>,
    #[serde(default = "distances")]
    pub lod_distances: Vec<f32>,
}

fn yes() -> bool {
    true
}

fn nine() -> f32 {
    9.0
}

fn twenty() -> f32 {
    20.0
}

fn distances() -> Vec<f32> {
    DISTANCES.to_vec()
}

impl Default for BuildingSettings {
    fn default() -> Self {
        Self {
            category: "generic".to_owned(),
            sound: "wood".to_owned(),
            hit_points: 500,
            textures: Purpose::Building.textures().to_owned(),
            can_burn: true,
            fire_spacing: nine(),
            fps: twenty(),
            collision_3d: true,
            joiner: false,
            auxiliary: false,
            gun_type: None,
            lod_distances: distances(),
        }
    }
}

impl BuildingSettings {
    /// What the `[Building]` section of a `rules.bob` says, over the defaults. What can't be used is a warning.
    pub fn of_rules(rules: &Values, problems: &mut Vec<Problem>) -> Self {
        let mut out = Self::default();
        let mut number = |key: &str, least: f32| -> Option<f32> {
            let text = rules.get(key)?;
            let value = text.parse::<f32>().ok().filter(|v| v.is_finite() && *v >= least);
            if value.is_none() {
                problems.push(Problem::warning(format!("rules.bob: {key} = {text} is no number for a building, the usual one is used")));
            }

            value
        };
        out.hit_points = number("HitPoints", 1.0).map_or(out.hit_points, |v| v as i32);
        out.fire_spacing = number("IncendiaryRadius", 0.5).unwrap_or(out.fire_spacing);
        out.fps = number("AnimationFPS", 1.0).unwrap_or(out.fps);
        for i in 0..DISTANCES.len() {
            out.lod_distances[i] = number(&format!("LODDistance{}", i + 1), 0.0).unwrap_or(DISTANCES[i]);
        }

        let text = |key: &str| rules.get(key).map(str::trim).filter(|t| !t.is_empty());
        if let Some(c) = text("Category") {
            out.category = c.to_ascii_lowercase();
        }

        if let Some(s) = text("AudioMaterial") {
            out.sound = s.to_ascii_lowercase();
        }

        if let Some(t) = text("TexturePath") {
            out.textures = names::folder(t);
        }

        let flag = |key: &str, usual: bool| if text(key).is_some() { rules.on(key) } else { usual };
        out.can_burn = flag("CanBurn", true);
        out.collision_3d = flag("Collision3D", true);
        out.joiner = flag("Joiner", false);
        out.auxiliary = flag("Auxiliary", false);
        out.gun_type = text("GunType").map(str::to_owned);
        out
    }

    /// The settings that can't be right.
    pub fn check(&self) -> Vec<Problem> {
        let mut out = vec![];
        if !CATEGORIES.contains(&self.category.as_str()) {
            out.push(Problem::error(format!("a building's category can't be '{}': it is one of {}", self.category, CATEGORIES.join(", "))));
        }

        if self.sound.is_empty() || !self.sound.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_') {
            out.push(Problem::error(format!("'{}' is no material of the game's sounds", self.sound)));
        }

        for (bad, what) in [
            (self.hit_points <= 0, "hit points"),
            (self.fps.is_nan() || !(1.0..=120.0).contains(&self.fps), "frames a second"),
            (self.fire_spacing.is_nan() || self.fire_spacing < 0.5, "spacing of the fires"),
        ] {
            if bad {
                out.push(Problem::error(format!("the {what} can't be that")));
            }
        }

        if self.category == "gate" && self.can_burn && self.hit_points < 100 {
            out.push(Problem::note("a gate with so few hit points falls to the first arrows"));
        }

        out
    }
}

/// A building's game files.
#[derive(Default)]
pub struct Made {
    /// Paths of the game and what they hold.
    pub files: Vec<(String, Arc<[u8]>)>,

    /// The textures its models name.
    pub textures: Vec<Stored>,
}

/// Makes a building's files. `key` is its name in the game, `folder` the kit's folder for it, `in_game` whether the game has a row for it.
/// Files are made as far as they can be, whatever `problems` says.
pub fn make<'a>(
    key: &str,
    folder: Option<&str>,
    scene: &'a Cas2File,
    settings: &BuildingSettings,
    in_game: bool,
    problems: &mut Vec<Problem>,
) -> Made {
    let mut out = Made::default();
    let target = format!("{FOLDER}/{key}");
    let parts = parts::sort(scene, problems);
    if parts.pieces.is_empty() {
        problems.push(Problem::error(
            "nothing in it is a building's: its drawn mesh is called piece01_destruct01_lod01 and its collision piece01_destruct01_collision3d",
        ));
        return out;
    }

    // What all cultures share has its textures in a folder of their own.
    let shared = folder.is_some_and(|f| f.split('/').next() == Some("global"));
    let textures = if shared { names::join(&settings.textures, "global") } else { settings.textures.clone() };
    let mut materials = Materials::new(&scene.materials, &textures);
    let mut file = |name: String, bytes: Vec<u8>| out.files.push((names::join(&target, &name), bytes.into()));
    for (piece, levels) in &parts.pieces {
        let mut drawn = 0;
        for (level, parts) in levels {
            for (ending, lods) in &parts.models {
                let name = format!("{key}_{piece}_{level}{ending}.rigid_model_v2");
                let lods = lods.iter().map(|(&number, items)| {
                    let at = (number.max(1) as usize - 1).min(settings.lod_distances.len().max(1) - 1);
                    let distance = settings.lod_distances.get(at).copied().unwrap_or(DISTANCES[0]);
                    let part = |i: &parts::Item<'a>| Some(Part { mesh: i.mesh()?, name: i.name, place: i.place, bone: -1 });
                    (distance, items.iter().filter_map(part).collect())
                });
                let model = Model { skeleton: "", lods: lods.collect() };
                if let Some(bytes) = model::file(&model, &mut materials, problems) {
                    file(name, bytes);
                    drawn += 1;
                }
            }
        }

        if drawn == 0 {
            problems.push(Problem::warning(format!("{piece} has nothing to draw: no {piece}_destruct01_lod01")));
        }
    }

    for (name, items) in &parts.clips {
        let bones = items.iter().enumerate();
        let bones = bones.filter_map(|(bone, i)| Some(Part { mesh: i.mesh()?, name: i.name, place: IDENTITY, bone: bone as i32 }));
        let model = Model {
            skeleton: clip::SKELETON,
            lods: vec![(settings.lod_distances.first().copied().unwrap_or(DISTANCES[0]), bones.collect())],
        };
        if let Some(bytes) = model::file(&model, &mut materials, problems) {
            file(format!("{key}_{name}.rigid_model_v2"), bytes);
            file(format!("{key}_{name}.anim"), clip::clip(scene, items, settings.fps, problems).encode());
        }
    }

    let options = logic::Options { fire_spacing: settings.fire_spacing };
    let made = logic::make(scene, &parts, &options, problems);
    for level in made.logic.pieces.iter().flat_map(|p| &p.levels) {
        if logic::inside_out(&level.collision) {
            problems.push(Problem::warning(format!("`{}` is inside out: flip its faces", level.collision.name)));
        }
    }

    // With nothing to hit (an error) there is nothing to say.
    if made.logic.pieces.iter().flat_map(|p| &p.levels).any(|l| !l.collision.faces.is_empty() || !l.gates.is_empty()) {
        file(format!("{key}_tech.cs2.parsed"), made.logic.bytes());
    }

    if let Some(zones) = logic::zones(&parts) {
        file(format!("{key}_zone_tech.xml"), zones.into_bytes());
    }

    if in_game {
        problems.push(Problem::note(format!("the game has a building called {key}: its entry in battlefield_buildings is kept")));
    } else {
        out.files.push((rows::path("battlefield_buildings", key), rows::battlefield_buildings(key, settings, made.height_map).into()));
    }

    let row = rows::models_building(key, folder, &write_ef_lines(&made.ef_lines), &write_docking_lines(&made.docking_lines));
    out.files.push((rows::path("models_building", key), row.into()));
    out.textures = materials.textures();
    out
}
