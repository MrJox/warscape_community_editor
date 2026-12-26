//! The tile generator (docs/plans/tile_generator.md): alternative variations of the vanilla land tiles by a seed, with more relief and,
//! in later phases, hills carrying woods, cliffs, rivers and roads. Pure: the editor's `tile_gen.rs` lays what it makes on the open tile.
//!
//! A [`Profile`](profile::Profile) (`tables/<game>/tile_gen.toml`) lists the stages in order with their settings. Each [`Stage`] reads the
//! [`Context`] (the tile's grid, its heights so far, the claims) and its own seed, and returns an [`Output`]: a height layer to add,
//! claims. A stage's seed comes from the tile's seed, its id and its rerolls ([`record::Record::stage_seed`]), so rerolling one stage
//! leaves the others' as they were. A new kind of feature is a new stage registered in [`STAGES`] and a line in the profiles.

pub mod batch;
pub mod claims;
pub mod cliff_sets;
pub mod cliffs;
pub mod erosion;
pub mod features;
pub mod forests;
pub mod landform;
pub mod noise;
pub mod profile;
pub mod record;
pub mod relief;
pub mod rivers;
pub mod roads;
pub mod textures;

use claims::{Claim, Claims};
use profile::{Params, Profile};
use record::Record;

/// The owner of a stage's terrain layers starts with this, then the stage's id (`tile_gen#relief`).
pub const OWNER: &str = "tile_gen#";

/// The band along the tile's edges claimed for the neighbours (metres): the relief fades to 0 over it.
pub const EDGE_BAND_M: f64 = 64.0;

/// The stages there are, by kind.
pub static STAGES: &[&dyn Stage] = &[
    &rivers::Rivers,
    &landform::Landform,
    &relief::Relief,
    &features::Features,
    &roads::Roads,
    &cliffs::Cliffs,
    &forests::Forests,
    &textures::Textures,
];

/// A stage by kind.
#[must_use]
pub fn stage_named(kind: &str) -> Option<&'static dyn Stage> {
    STAGES.iter().copied().find(|s| s.kind() == kind)
}

/// The tile's height map as the stages see it: its pixels and where they are on the tile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    /// Pixels across and down.
    pub w: u32,
    pub h: u32,

    /// Metres a pixel, across and down.
    pub mpp: (f64, f64),

    /// How far the height map reaches past the tile's edges (metres; a bordered tile's neighbours' ground).
    pub border: f64,

    /// The tile's size (metres, x and z).
    pub extent: (f64, f64),

    /// The height map's units a metre of the tile is (2 for a battle tile: the height map holds the game's units, the editor shows
    /// half of them as metres; the tile database's `unit_scale`).
    pub unit_scale: f64,
}

impl Grid {
    /// A pixel's place on the tile (x, z from its corner; outside it in the border).
    #[must_use]
    pub fn place(&self, x: u32, y: u32) -> [f64; 2] {
        [f64::from(x) * self.mpp.0 - self.border, f64::from(y) * self.mpp.1 - self.border]
    }

    /// Whether a pixel is on the tile (its edges included).
    #[must_use]
    pub fn on_tile(&self, x: u32, y: u32) -> bool {
        let [px, pz] = self.place(x, y);
        let e = 1e-6;
        px >= -e && pz >= -e && px <= self.extent.0 + e && pz <= self.extent.1 + e
    }

    /// A value per pixel (`values`, row after row) at a place on the tile (bilinear; clamped to the map).
    #[must_use]
    pub fn sample(&self, values: &[f32], x: f64, z: f64) -> f64 {
        let fx = ((x + self.border) / self.mpp.0).clamp(0.0, f64::from(self.w - 1));
        let fz = ((z + self.border) / self.mpp.1).clamp(0.0, f64::from(self.h - 1));
        let (i, j) = (fx.floor() as u32, fz.floor() as u32);
        let (i1, j1) = ((i + 1).min(self.w - 1), (j + 1).min(self.h - 1));
        let (u, v) = (fx - f64::from(i), fz - f64::from(j));
        let at = |i: u32, j: u32| f64::from(values[(j * self.w + i) as usize]);
        let a = at(i, j) * (1.0 - u) + at(i1, j) * u;
        let b = at(i, j1) * (1.0 - u) + at(i1, j1) * u;
        a * (1.0 - v) + b * v
    }

    #[must_use]
    pub fn pixels(&self) -> usize {
        self.w as usize * self.h as usize
    }
}

/// What a stage reads.
pub struct Context<'a> {
    pub grid: &'a Grid,
    pub profile: &'a Profile,

    /// The heights so far (the height map's units, the game's: a pixel each, row after row): the tile's own and the earlier stages'
    /// layers.
    pub heights: Vec<f32>,
    pub claims: Claims,

    /// The height patches the earlier stages made.
    pub patches: Vec<crate::height_patch::HeightPatch>,

    /// Whether the game's files have a building key (the building list of the Assembly Kits and of the packs loaded; none known
    /// without them): which cliff set there is.
    pub known: &'a (dyn Fn(&str) -> bool + Sync),
}

impl Context<'_> {
    /// How far the heights on the tile span (the height map's units; the border left out).
    #[must_use]
    pub fn span(&self) -> f64 {
        span_on_tile(self.grid, |i| f64::from(self.heights[i]))
    }
}

/// How far a value per pixel spans over the pixels on the tile.
pub fn span_on_tile(grid: &Grid, value: impl Fn(usize) -> f64) -> f64 {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for y in 0..grid.h {
        for x in 0..grid.w {
            if grid.on_tile(x, y) {
                let v = value(y as usize * grid.w as usize + x as usize);
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }
    }

    if hi >= lo { hi - lo } else { 0.0 }
}

/// What a stage made.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Output {
    /// A height layer to add over what is there (the height map's units, a pixel each, row after row), None for none.
    pub height: Option<Vec<f32>>,

    /// Height patches to make as elements (each owning its height layer; the stages after see their heights).
    pub patches: Vec<crate::height_patch::HeightPatch>,

    /// Biome areas to make as elements (woods).
    pub areas: Vec<WoodArea>,

    /// Texture rules for the tile's (named [`textures::PREFIX`] first).
    pub rules: Vec<crate::texture_rules::Rule>,

    /// Buildings to make as elements (cliff pieces, rocks).
    pub buildings: Vec<GenBuilding>,

    /// Procedural roads to make as elements.
    pub roads: Vec<GenRoad>,

    /// Rivers to make as elements (in place of the kit's, [`Claims::old_rivers`]).
    pub rivers: Vec<GenRiver>,

    /// The kit's paint to take off the tile's ground (a painted road, a river's bed), None to leave it.
    pub unpaint: Option<roads::Unpaint>,

    /// The cells it claimed.
    pub claims: Vec<(usize, Claim)>,

    /// The claims it took off cells (before those it claimed): the water of a kit river it replaced.
    pub unclaims: Vec<(usize, Claim)>,

    /// What it made, for the user.
    pub summary: String,
}

/// A biome area a stage made: its closed outline (x, z on the tile), its biome's name and its seed, and the edge band (metres, the
/// trees' density at the boundary) its biome takes when the tile takes it in.
#[derive(Clone, Debug, PartialEq)]
pub struct WoodArea {
    pub outline: Vec<[f64; 2]>,
    /// Clearings inside it (closed outlines), made as plain vegetation exclusion polygons, which its contents keep off.
    pub clearings: Vec<Vec<[f64; 2]>>,
    pub biome: String,
    pub seed: u64,
    pub edge: Option<(f32, f32)>,
}

/// A building a stage made: its key, where its origin stands (x, z on the tile, y the height in the editor's metres: the height map's
/// units over the unit scale) and how it is turned (world = rotation x local; its local y up).
#[derive(Clone, Debug, PartialEq)]
pub struct GenBuilding {
    pub key: String,
    pub position: [f64; 3],
    pub rotation: wce_foundation::math::Double3x3,
}

/// A procedural road a stage made: its points (x, z on the tile; the editor puts them on the ground), its road type, width (metres),
/// fences (`none`, `left`, `right`, `both`) and how many of them are destroyed (0 to 1), its seed.
#[derive(Clone, Debug, PartialEq)]
pub struct GenRoad {
    pub points: Vec<[f64; 2]>,
    pub road_type: String,
    pub width: f64,
    pub fences: String,
    pub fence_damage: f64,
    pub seed: u64,
}

/// A river a stage made: its points (x, z on the tile; the editor puts its ends at a link on it), its full width at each point
/// (metres), its water at each point (the height map's units, the river file's heights: the valley was cut for it), its points marked a cliff bank and on which side (1: its left, going along it; -1: its right), a ford (its
/// place and its length, metres), its shore biome and how thick its reeds and its stones are (`shores::AMOUNTS`' names).
#[derive(Clone, Debug, PartialEq)]
pub struct GenRiver {
    pub points: Vec<[f64; 2]>,
    pub widths: Vec<f64>,
    pub water: Vec<f64>,
    pub cliffs: Vec<(usize, f64)>,
    pub ford: Option<([f64; 2], f64)>,
    pub shore_biome: String,
    pub reeds: String,
    pub stones: String,
}

/// A step of the generator.
pub trait Stage: Sync {
    /// Its kind, as profiles name it.
    fn kind(&self) -> &'static str;

    /// Makes its part of the tile from the context, its settings and its seed.
    ///
    /// # Errors
    ///
    /// It cannot (its settings are wrong for the tile, or there is no room for it).
    fn run(&self, cx: &Context, params: &Params, seed: u64) -> Result<Output, String>;

    /// Its main settings, for the Generate tile panel (the rest stay the profile's).
    fn knobs(&self) -> &'static [Knob] {
        &[]
    }
}

/// A main setting of a stage, which the Generate tile panel shows: drawn by the seed from the profile's range until set to a value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Knob {
    /// Its key in the stage's settings.
    pub key: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub kind: KnobKind,
}

/// What a knob holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum KnobKind {
    /// A number from `min` to `max` (whole numbers when `whole`), in `unit`.
    Number { min: f64, max: f64, whole: bool, unit: KnobUnit },

    /// One of the names the profile's weights at the knob's key weigh (set as that name alone: a biome, a road type).
    Choice,
}

/// A knob's unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KnobUnit {
    /// None (a count, or a plain number).
    Plain,
    Metres,

    /// The game's units (heights).
    Units,
    Degrees,

    /// A share, 0 to 1 (shown as a percentage).
    Share,
}

/// A stage's output in a run, with its id.
#[derive(Clone, Debug, PartialEq)]
pub struct StageOutput {
    pub id: String,
    pub output: Output,
}

/// Runs a profile's stages over a tile whose heights are `base` (the height map's units, a pixel of `grid` each) and whose places are
/// claimed as `claims` says (its edge band, and what the tile has already: water, roads, buildings; [`Claims::new`]), with the record's
/// seeds; `known` says which building keys the game's files have ([`Context::known`]). The same inputs give the same outputs.
///
/// # Errors
///
/// A stage's kind is unknown, or a stage fails.
pub fn run(
    profile: &Profile,
    grid: &Grid,
    base: &[f32],
    claims: Claims,
    record: &Record,
    known: &(dyn Fn(&str) -> bool + Sync),
) -> Result<Vec<StageOutput>, String> {
    if base.len() != grid.pixels() {
        return Err(format!("{} heights for a height map of {} x {}", base.len(), grid.w, grid.h));
    }

    let profile = &record.applied(profile);
    let mut cx = Context { grid, profile, heights: base.to_vec(), claims, patches: vec![], known };
    let mut outs = vec![];
    for sc in &profile.stages {
        let stage = stage_named(&sc.kind).ok_or_else(|| format!("profile {}: no stage of kind {}", profile.name, sc.kind))?;
        let output = stage.run(&cx, &Params(&sc.params), record.stage_seed(sc.id())).map_err(|e| format!("{}: {e}", sc.id()))?;
        if let Some(h) = &output.height {
            for (a, b) in cx.heights.iter_mut().zip(h) {
                *a += b;
            }
        }

        for patch in &output.patches {
            for (x, y, v) in patch.raster(grid) {
                cx.heights[y as usize * grid.w as usize + x as usize] += v;
            }
        }

        for &(cell, claim) in &output.unclaims {
            cx.claims.unmark(cell, claim);
        }

        for &(cell, claim) in &output.claims {
            cx.claims.mark(cell, claim);
        }

        cx.patches.extend(output.patches.iter().cloned());

        outs.push(StageOutput { id: sc.id().to_owned(), output });
    }

    Ok(outs)
}

/// How much of the relief stands at a place: 0 at the edges, 1 from `fade` in, smoothly.
#[must_use]
pub fn edge_weight(x: f64, z: f64, extent: (f64, f64), fade: f64) -> f64 {
    if fade <= 0.0 {
        return 1.0;
    }

    let d = x.min(z).min(extent.0 - x).min(extent.1 - z).max(0.0);
    let t = (d / fade).min(1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn claims_of(g: &Grid) -> Claims {
        Claims::new(g.extent, EDGE_BAND_M)
    }

    pub(crate) fn grid(cells: u32) -> Grid {
        // A bordered tile's height map: a cell of border round it, 4 metres a pixel.
        let extent = f64::from(cells) * 128.0;
        let w = (cells + 2) * 32 + 1;
        Grid { w, h: w, mpp: (4.0, 4.0), border: 128.0, extent: (extent, extent), unit_scale: 2.0 }
    }

    #[test]
    fn a_knob_set_holds_its_stage_and_leaves_the_others() {
        // Every knob is a setting the shipped profiles' stages have.
        for p in &profile::PROFILES.shipped().profiles {
            for sc in &p.stages {
                for k in stage_named(&sc.kind).unwrap().knobs() {
                    assert!(sc.params.contains_key(k.key), "{}: {} has no {}", p.name, sc.id(), k.key);
                }
            }
        }

        let g = grid(4);
        let base = vec![0.0f32; g.pixels()];
        let rugged = profile::PROFILES.shipped().named("rugged").unwrap();
        let mut r = Record::new(9, "rugged");
        let plain = run(rugged, &g, &base, tests::claims_of(&g), &r, &|_| false).unwrap();
        r.set("forests", "cover", Some(toml::Value::Float(0.3)));
        let set = run(rugged, &g, &base, tests::claims_of(&g), &r, &|_| false).unwrap();
        let of = |outs: &[StageOutput], id: &str| outs.iter().find(|o| o.id == id).unwrap().output.clone();
        assert_eq!(of(&plain, "landform"), of(&set, "landform"));
        assert_eq!(of(&plain, "cliffs"), of(&set, "cliffs"));
        assert_ne!(of(&plain, "forests"), of(&set, "forests"));
        assert!(of(&set, "forests").summary.contains("30 %"), "{}", of(&set, "forests").summary);
    }

    #[test]
    fn the_same_record_makes_the_same_tile_and_a_reroll_changes_its_stage() {
        let g = grid(4);
        let profile = profile::PROFILES.shipped().named("plains").unwrap().clone();
        let base = vec![0.0f32; g.pixels()];
        let r = Record::new(9, "plains");
        let a = run(&profile, &g, &base, crate::tile_gen::tests::claims_of(&g), &r, &|_| false).unwrap();
        assert_eq!(a, run(&profile, &g, &base, crate::tile_gen::tests::claims_of(&g), &r, &|_| false).unwrap(), "deterministic");
        let mut rerolled = r.clone();
        rerolled.reroll("landform");
        assert_ne!(a, run(&profile, &g, &base, crate::tile_gen::tests::claims_of(&g), &rerolled, &|_| false).unwrap());
        assert!(run(&profile, &g, &base[1..], crate::tile_gen::tests::claims_of(&g), &r, &|_| false).is_err());

        let mut odd = profile.clone();
        odd.stages[0].kind = "nothing".to_owned();
        assert!(
            run(&odd, &g, &base, crate::tile_gen::tests::claims_of(&g), &r, &|_| false).unwrap_err().contains("no stage of kind nothing")
        );
    }

    #[test]
    fn the_grid_knows_the_tile_from_its_border() {
        let g = grid(4);
        assert_eq!(g.place(32, 32), [0.0, 0.0]);
        assert!(g.on_tile(32, 32) && g.on_tile(160, 160) && !g.on_tile(31, 40) && !g.on_tile(161, 40));
        assert_eq!(edge_weight(0.0, 100.0, (512.0, 512.0), 64.0), 0.0);
        assert_eq!(edge_weight(100.0, 100.0, (512.0, 512.0), 64.0), 1.0);
    }
}
