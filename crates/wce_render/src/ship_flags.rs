//! A ship's cloth flags (docs/re/cloth.md, "Cloth flags"): the ships whose folder has a `flags.rigid_model_v2` fly a faction flag or a unit
//! flag at each of its NonRenderable markers, each a vertex cloth model of the 3D UI's default skin with its own textures and colours,
//! simulated by the sails' solver in the wind of its own [`FlagWind`](crate::cloth_sim::FlagWind).
//!
//! The game (`SHIP_ENTITY_DISPLAY::MANAGER::register_ship`): the unit flags first (`naval_group_flag_01..04_lod1`), then the faction
//! flags (`naval_faction_flag_01..04_lod1`), a marker the identity (or missing) making none.

use std::collections::HashMap;
use std::sync::Arc;

use rpfm_lib::files::rigidmodel::materials::MaterialType;
use wce_foundation::math::Float4x4;
use wce_scene::render_scene::{ClothFrame, RgbaImage};

use crate::cloth_sim::{FLAG_FRAME_DT, FlagWind, VertexClothRig, VertexClothSim};
use crate::unit_assembly::Reader;
use crate::unit_catalog::{NavalUnit, UnitCatalog, hex_colour};

const FACTION_FLAG_MODEL: &str = "ui/3dui/models/default/naval_faction_flag.rigid_model_v2";
const FACTION_FLAG_BASE: &str = "ui/3dui/textures/default/naval_flag_diffuse.png";

/// Where the faction's emblem goes on the flag's base picture (`create_cloth_flag_for_faction`: 0xe6, 0xf).
const EMBLEM_AT: (usize, usize) = (230, 15);

/// The unit flags' alliance colour: the player's (`ALLIANCE_COLOUR_PLAYER`, 255 185 0). The editor has no player: every ship shown is
/// the player's (user, 2026-12-10).
const PLAYER_COLOUR: &str = "FFB900";

/// One flag of a ship.
#[derive(Clone, Debug)]
pub struct ShipFlag {
    /// Its cloth model.
    pub model: String,

    /// Its marker in the ship's space. The game takes the marker's translation through the ship's world and keeps the marker's rotation
    /// as the flag's (`NAVAL_FLAG_INSTANCE::draw`): the flag doesn't turn with the ship (not confirmed in game; user, 2026-12-10).
    pub marker: Float4x4,

    /// A faction flag's diffuse: the base picture with the faction's emblem on it.
    pub diffuse: Option<Arc<RgbaImage>>,

    /// A unit flag's colour mask.
    pub mask: Option<String>,

    /// Its colour group: a faction flag's uniform colours (primary, secondary, tertiary, primary), a unit flag's alliance colour then white.
    pub colours: [[f32; 3]; 4],
    pub rig: Arc<VertexClothRig>,
}

/// A flag in motion: its cloth and its wind.
#[derive(Clone, Debug)]
pub struct FlagCloth {
    /// The flag's model, to tell when the ship's flags changed.
    pub model: String,
    sim: VertexClothSim,
    wind: FlagWind,

    /// Its particles after the last frame.
    pub positions: Arc<Vec<[f32; 3]>>,
}

impl FlagCloth {
    /// At rest, its wind's walk and the cloth's phases from `seed`.
    pub fn new(flag: &ShipFlag, seed: u64) -> Self {
        let sim = VertexClothSim::new(&flag.rig, seed);
        let positions = Arc::new(sim.positions());
        Self { model: flag.model.clone(), sim, wind: FlagWind::new(seed), positions }
    }

    /// One drawn frame at time `t` (`NAVAL_FLAG_INSTANCE::draw`): a step of its wind, then of its cloth by [`FLAG_FRAME_DT`], whatever
    /// the frame's length (the game's flags move faster at higher frame rates).
    pub fn step(&mut self, t: f32) {
        let wind = self.wind.step();
        self.sim.update(FLAG_FRAME_DT, t, wind);
        self.positions = Arc::new(self.sim.positions());
    }

    /// What the scene draws of it this frame.
    pub fn frame(&self, flag: &ShipFlag) -> ClothFrame {
        ClothFrame { positions: self.positions.clone(), diffuse: flag.diffuse.clone(), mask: flag.mask.clone() }
    }
}

/// A ship's flags: none when its folder (`variantmeshes/_variantmodels/ships/<models_naval key>`) has no `flags.rigid_model_v2`.
pub fn ship_flags(read: &Reader, catalog: &UnitCatalog, naval: &NavalUnit, faction: &str) -> Vec<ShipFlag> {
    let path = format!("variantmeshes/_variantmodels/ships/{}/flags.rigid_model_v2", naval.model.to_lowercase());
    let Some(markers) = read(&path).and_then(|bytes| wce_formats::rigid_model::decode(&bytes).ok()) else { return vec![] };
    let marker = |name: &str| -> Option<Float4x4> {
        let at = |name: &str| {
            let lod = markers.lods().first()?;
            let block = lod
                .mesh_blocks()
                .iter()
                .find(|b| *b.mesh().material_type() == MaterialType::NonRenderable && b.material().name() == name)?;
            let m = block.material().matrix1();
            let rows = [m.m11, m.m12, m.m13, m.m14, m.m21, m.m22, m.m23, m.m24, m.m31, m.m32, m.m33, m.m34];
            let mut out = Float4x4::IDENTITY;
            for (r, row) in out.m.iter_mut().take(3).enumerate() {
                row.copy_from_slice(&rows[r * 4..r * 4 + 4]);
            }

            Some(out).filter(|m| *m != Float4x4::IDENTITY)
        };

        // The game asks again with `lod[0]` after the name when the first answer is the identity.
        at(name).or_else(|| at(&format!("{name}lod[0]")))
    };

    let mut rigs: HashMap<String, Option<Arc<VertexClothRig>>> = HashMap::new();
    let mut rig = |model: &str| {
        rigs.entry(model.to_owned())
            .or_insert_with(|| {
                let bytes = read(model)?;
                let model = wce_formats::rigid_model::decode(&bytes).ok()?;
                VertexClothRig::of(&model).map(Arc::new)
            })
            .clone()
    };

    let mut flags = vec![];
    let (digit, letter) = unit_flag_kind(&naval.class, &naval.category);
    let unit_model = format!("ui/3dui/models/default/naval_flag_group_{letter}.rigid_model_v2");
    let white = [1.0; 3];
    for k in 1..=4 {
        let (Some(marker), Some(rig)) = (marker(&format!("naval_group_flag_0{k}_lod1")), rig(&unit_model)) else { continue };
        flags.push(ShipFlag {
            model: unit_model.clone(),
            marker,
            diffuse: None,
            mask: Some(format!("ui/3dui/textures/default/naval_flag_group_{letter}_0{digit}_mask.dds")),
            colours: [hex_colour(PLAYER_COLOUR), white, white, white],
            rig,
        });
    }

    let uniform = catalog.uniform_colours.get(faction).copied().unwrap_or([white; 3]);
    let mut diffuse = None;
    for k in 1..=4 {
        let (Some(marker), Some(rig)) = (marker(&format!("naval_faction_flag_0{k}_lod1")), rig(FACTION_FLAG_MODEL)) else { continue };
        let diffuse = diffuse.get_or_insert_with(|| faction_flag_diffuse(read, catalog, faction)).clone();
        flags.push(ShipFlag {
            model: FACTION_FLAG_MODEL.to_owned(),
            marker,
            diffuse,
            mask: None,
            colours: [uniform[0], uniform[1], uniform[2], uniform[0]],
            rig,
        });
    }

    flags
}

/// A unit flag's kind, (digit, letter), by `naval_units.class` and `.category` (`create_cloth_flag_for_unit`): the letter picks its model,
/// both its mask. Transports, strike and fire ships, and heavy missile ships, take 2b.
pub fn unit_flag_kind(class: &str, category: &str) -> (char, char) {
    match (class, category) {
        ("shp_mel", "heavy_ship") => ('2', 'd'),
        ("shp_mel", "medium_ship") => ('4', 'd'),
        ("shp_mel", "light_ship") => ('5', 'd'),
        ("shp_mis", "medium_ship") => ('4', 'b'),
        ("shp_mis", "light_ship") => ('5', 'b'),
        ("shp_art", "heavy_ship") => ('2', 'c'),
        ("shp_art", "medium_ship") => ('4', 'c'),
        ("shp_art", "light_ship") => ('5', 'c'),
        _ => ('2', 'b'),
    }
}

/// A faction flag's diffuse (`CLOTH_FLAG::create_composite_texture`): the base picture with the faction's `mon_256.png` over it at
/// [`EMBLEM_AT`]; `None` (the model's own diffuse) when the base picture doesn't read.
fn faction_flag_diffuse(read: &Reader, catalog: &UnitCatalog, faction: &str) -> Option<Arc<RgbaImage>> {
    let png = |path: &str| {
        let bytes = read(path)?;
        let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).ok()?.into_rgba8();
        Some((image.width() as usize, image.height() as usize, image.into_raw()))
    };

    let (width, height, base) = png(FACTION_FLAG_BASE)?;
    let emblem = catalog.flags_paths.get(faction).and_then(|folder| png(&format!("{folder}/mon_256.png")));
    let rgba = match emblem {
        Some((w, h, over)) => compose(&base, width, height, &over, w, h, EMBLEM_AT),
        None => base,
    };

    Some(Arc::new(RgbaImage { key: format!("naval_faction_flag|{faction}"), width: width as u32, height: height as u32, rgba }))
}

/// `over` (RGBA, `w` x `h`) on `base` (RGBA, `width` x `height`) at `at`, as the game composes a faction flag: each channel
/// `over·a/255 + base·(255 − a)/255` (each term truncated) where the emblem's alpha `a` is not 0, the base's alpha kept; nothing when the
/// emblem doesn't fit strictly inside. The game puts the emblem's red into the blue channel and its blue into the red one
/// (`create_composite_texture` reads the emblem's bytes 2, 1, 0 for the base's 0, 1, 2; both pictures come from
/// `IMAGE_LOADER::create_image8888_from_file`): copied here (not confirmed in game).
fn compose(base: &[u8], width: usize, height: usize, over: &[u8], w: usize, h: usize, at: (usize, usize)) -> Vec<u8> {
    let mut out = base.to_vec();
    if w == 0 || h == 0 || w + at.0 >= width || h + at.1 >= height {
        return out;
    }

    for y in 0..h {
        for x in 0..w {
            let o = &over[(y * w + x) * 4..][..4];
            let a = u32::from(o[3]);
            if a == 0 {
                continue;
            }

            let i = ((y + at.1) * width + x + at.0) * 4;
            for (c, from) in [(0, 2), (1, 1), (2, 0)] {
                out[i + c] = (u32::from(o[from]) * a / 255 + u32::from(base[i + c]) * (255 - a) / 255) as u8;
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::{compose, unit_flag_kind};

    #[test]
    fn unit_flags_by_class_and_category() {
        assert_eq!(unit_flag_kind("shp_mel", "heavy_ship"), ('2', 'd'));
        assert_eq!(unit_flag_kind("shp_art", "light_ship"), ('5', 'c'));
        assert_eq!(unit_flag_kind("shp_mis", "heavy_ship"), ('2', 'b'));
        assert_eq!(unit_flag_kind("shp_trn", "light_ship"), ('2', 'b'));
    }

    #[test]
    fn the_emblem_goes_on_swapped_and_blended() {
        let base = vec![100u8; 4 * 4 * 4];
        // Opaque red, half-transparent green, a transparent pixel.
        let over = [255, 0, 0, 255, 0, 255, 0, 128, 9, 9, 9, 0];
        let out = compose(&base, 4, 4, &over, 3, 1, (0, 1));
        assert_eq!(&out[16..20], &[0, 0, 255, 100], "red lands in blue, the base's alpha kept");
        assert_eq!(&out[20..24], &[49, 177, 49, 100]);
        assert_eq!(&out[24..28], &[100, 100, 100, 100], "transparent: the base");
        // Not strictly inside: nothing.
        assert_eq!(compose(&base, 4, 4, &over, 3, 1, (1, 1)), base);
    }
}
