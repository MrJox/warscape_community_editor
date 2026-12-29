//! Shores (docs/plans/rivers.md, step 10): reeds, water lilies and stones along a river's or a lake's water, laid along the water the
//! editor knows rather than found in the heights.
//!
//! - **Reed beds**: clumps where a smooth noise along the shore is high (dense inside, thinning at their edge, gaps between), each bed
//!   mostly one kind of reed. They stand in the shallows (up to [`ShoreSettings::shallows`] deep) and on the wet bank up to
//!   [`ShoreSettings::wet_bank`] metres from the water.
//! - **Water lilies**: a few patches on the water a little further out, up to [`LILY_DEPTH`] deep.
//! - **Stones**: small ones strung along the waterline (where the ground is within [`WATERLINE_HEIGHT`] of the water, near its edge), in
//!   runs where another noise is high, and now and then a bigger one on the bank.
//!
//! Each place of a half-metre grid draws its own numbers from the seed and its cell, and the noises are of the place too, so a shore keeps
//! what it has where nothing changed when its water is edited elsewhere. Everything is in the editor's metres.
//!
//! The reeds, lilies, stones and the banks' decals, rocks and mounds are the water's shore layers ([`shore_layers`]), laid by the biomes'
//! generator (`crate::layers`, docs/plans/shore_biomes.md); the fords, cliff banks and rapids are the river's own (`WaterFeatures`, and
//! after the layers in [`place`]).

use crate::biomes::Props;
use crate::layers::{
    CELL, Cell, Chance, Clump, Draw, Edge, FULL, Features, Flags, Grid, Group, Here, Item, Keys, Kind, Lay, Layer, Num, Offset, Pick,
    Place, Region, Shape, Size, Span, Stand, Station, lay,
};
use crate::scatter::{cell_numbers, noise, segment_distance};

/// What shores are made of (the app's `tables/<game>/shores.toml` and the mods' and the user's `shores_*.toml` over it, as the road
/// fences: `user_files`): each list's keys, a place picking one.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ShoreKeys {
    pub reeds: Vec<String>,
    pub lilies: Vec<String>,
    pub stones: Vec<String>,
    pub ford_stones: Vec<String>,
    pub bank_stones: Vec<String>,
    pub bank_rocks: Vec<String>,
    pub bank_mounds: Vec<String>,
    pub shore_decals: Vec<String>,
    pub bed_decals: Vec<String>,
    pub splash: String,

    /// A river's cliff banks' pieces (buildings, chained along the bank, their rock face on their -z side); none: no pieces, the ground
    /// raised alone.
    #[serde(default)]
    pub cliffs: Vec<String>,

    /// The rocks at a cliff bank's ends (buildings, a few metres big), over where its face meets the bank; none: no rocks.
    #[serde(default)]
    pub cliff_ends: Vec<String>,

    /// A river's rapids' rocks (buildings) and how tall each is over its origin (metres: sunk by it, so that it stands a metre or two
    /// out of the water); none: no rapids.
    #[serde(default)]
    pub rapids: Vec<RapidRock>,

    /// A sea coast's (docs/plans/shore_biomes.md, step 7; none: the coast's presets take the river's stones and decals instead): its
    /// rocks (buildings, a few metres big, from the shallows up the beach), its small rocks (buildings, in clumps by the waterline), the
    /// beach decals laid along it under the water (big: 24 m), the dirt decals strewn over its beach and shallows, the rock decals up its
    /// beach and the stones (vegetation) in clumps on a sandy beach.
    #[serde(default)]
    pub coast_rocks: Vec<String>,
    #[serde(default)]
    pub coast_stones: Vec<String>,
    #[serde(default)]
    pub beach_decals: Vec<String>,
    #[serde(default)]
    pub coast_decals: Vec<String>,
    #[serde(default)]
    pub coast_rock_decals: Vec<String>,
    #[serde(default)]
    pub beach_stones: Vec<String>,

    /// A river's waterfall (docs/plans/shore_biomes.md, step 8; none: no curtain, no splash): its curtain (an effect, some 6 m wide:
    /// several across a wide river) and its pool's splash (an effect).
    #[serde(default)]
    pub falls: Vec<String>,
    #[serde(default)]
    pub falls_splash: Vec<String>,
    /// Its pool's mist (effects, some 15 m across) and the water splashing on the rocks at its foot (effects).
    #[serde(default)]
    pub falls_mist: Vec<String>,
    #[serde(default)]
    pub falls_rock_splash: Vec<String>,
}

/// A rock of a river's rapids: its building and how far its top stands over its origin (metres).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RapidRock {
    pub key: String,
    pub top: f32,
}

impl Default for ShoreKeys {
    /// The built-in table.
    fn default() -> Self {
        KEYS.shipped().clone()
    }
}

/// The shipped file's name, in the app's tables folder.
pub const FILE_NAME: &str = "shores.toml";

/// The shipped files as built into the editor, by game.
pub const BUILT_IN: crate::user_files::BuiltIn = &[
    ("attila", include_str!("../../../tables/attila/shores.toml")),
    ("rome_2", include_str!("../../../tables/rome_2/shores.toml")),
    ("thrones_of_britannia", include_str!("../../../tables/thrones_of_britannia/shores.toml")),
];

/// The table, from the files ([`load`]) or as built in.
pub static KEYS: crate::user_files::Registry<ShoreKeys> = crate::user_files::Registry::new(FILE_NAME, BUILT_IN, parse_with);

/// A file over the vanilla one: each list it has in place of the vanilla one's.
#[derive(Debug, Default, serde::Deserialize)]
struct Custom {
    reeds: Option<Vec<String>>,
    lilies: Option<Vec<String>>,
    stones: Option<Vec<String>>,
    ford_stones: Option<Vec<String>>,
    bank_stones: Option<Vec<String>>,
    bank_rocks: Option<Vec<String>>,
    cliffs: Option<Vec<String>>,
    cliff_ends: Option<Vec<String>>,
    rapids: Option<Vec<RapidRock>>,
    bank_mounds: Option<Vec<String>>,
    shore_decals: Option<Vec<String>>,
    bed_decals: Option<Vec<String>>,
    splash: Option<String>,
    coast_rocks: Option<Vec<String>>,
    coast_stones: Option<Vec<String>>,
    beach_decals: Option<Vec<String>>,
    coast_decals: Option<Vec<String>>,
    coast_rock_decals: Option<Vec<String>>,
    beach_stones: Option<Vec<String>>,
    falls: Option<Vec<String>>,
    falls_splash: Option<Vec<String>>,
    falls_mist: Option<Vec<String>>,
    falls_rock_splash: Option<Vec<String>>,
}

/// Reads the vanilla shores file and the files over it, in order.
///
/// # Errors
///
/// One is not TOML of its shape, or a list is empty, or a key is.
pub fn parse_with(vanilla: &str, extras: &[crate::user_files::Extra]) -> Result<ShoreKeys, String> {
    let mut k: ShoreKeys = toml::from_str(vanilla).map_err(|e| format!("{FILE_NAME}: {e}"))?;
    for c in crate::user_files::read_extras::<Custom>(extras)? {
        for (list, over) in [
            (&mut k.reeds, c.reeds),
            (&mut k.lilies, c.lilies),
            (&mut k.stones, c.stones),
            (&mut k.ford_stones, c.ford_stones),
            (&mut k.bank_stones, c.bank_stones),
            (&mut k.bank_rocks, c.bank_rocks),
            (&mut k.bank_mounds, c.bank_mounds),
            (&mut k.shore_decals, c.shore_decals),
            (&mut k.bed_decals, c.bed_decals),
            (&mut k.cliffs, c.cliffs),
            (&mut k.cliff_ends, c.cliff_ends),
            (&mut k.coast_rocks, c.coast_rocks),
            (&mut k.coast_stones, c.coast_stones),
            (&mut k.beach_decals, c.beach_decals),
            (&mut k.coast_decals, c.coast_decals),
            (&mut k.coast_rock_decals, c.coast_rock_decals),
            (&mut k.beach_stones, c.beach_stones),
            (&mut k.falls, c.falls),
            (&mut k.falls_splash, c.falls_splash),
            (&mut k.falls_mist, c.falls_mist),
            (&mut k.falls_rock_splash, c.falls_rock_splash),
        ] {
            if let Some(over) = over {
                *list = over;
            }
        }

        if let Some(splash) = c.splash {
            k.splash = splash;
        }

        if let Some(rapids) = c.rapids {
            k.rapids = rapids;
        }
    }

    for (name, list) in [
        ("reeds", &k.reeds),
        ("lilies", &k.lilies),
        ("stones", &k.stones),
        ("ford_stones", &k.ford_stones),
        ("bank_stones", &k.bank_stones),
        ("shore_decals", &k.shore_decals),
        ("bed_decals", &k.bed_decals),
    ] {
        if list.is_empty() {
            return Err(format!("{FILE_NAME}: {name} needs one key at least"));
        }
    }

    // The bank's rocks and mounds may be none (a game without such pieces); no list has an empty key.
    for (name, list) in [
        ("reeds", &k.reeds),
        ("lilies", &k.lilies),
        ("stones", &k.stones),
        ("ford_stones", &k.ford_stones),
        ("bank_stones", &k.bank_stones),
        ("bank_rocks", &k.bank_rocks),
        ("bank_mounds", &k.bank_mounds),
        ("shore_decals", &k.shore_decals),
        ("bed_decals", &k.bed_decals),
        ("cliffs", &k.cliffs),
        ("cliff_ends", &k.cliff_ends),
        ("coast_rocks", &k.coast_rocks),
        ("coast_stones", &k.coast_stones),
        ("beach_decals", &k.beach_decals),
        ("coast_decals", &k.coast_decals),
        ("coast_rock_decals", &k.coast_rock_decals),
        ("beach_stones", &k.beach_stones),
        ("falls", &k.falls),
        ("falls_splash", &k.falls_splash),
        ("falls_mist", &k.falls_mist),
        ("falls_rock_splash", &k.falls_rock_splash),
    ] {
        if list.iter().any(|v| v.trim().is_empty()) {
            return Err(format!("{FILE_NAME}: {name} has an empty key"));
        }
    }

    if k.rapids.iter().any(|r| r.key.trim().is_empty() || r.top.is_nan() || r.top <= 0.0) {
        return Err(format!("{FILE_NAME}: rapids has an empty key or a top not over 0"));
    }

    if k.splash.trim().is_empty() {
        return Err(format!("{FILE_NAME}: splash is empty"));
    }

    Ok(k)
}

/// Reads a game's shores files in the tables folder, those of the mods loaded (`mods`) too: the table from then on.
pub fn load(tables: &std::path::Path, game: &str, mods: &[String]) {
    KEYS.load(tables, game, mods);
}

/// The table: the files' last read, else the built-in one.
#[must_use]
pub fn keys() -> &'static ShoreKeys {
    KEYS.get()
}

/// A list's key at an index (wrapped).
fn pick(list: &[String], i: usize) -> &str {
    &list[i % list.len()]
}

/// How deep lilies float at most (metres), and how far from the water's edge stones lie either side (metres).
pub const LILY_DEPTH: f32 = 1.5;
pub const WATERLINE: f32 = 1.5;

/// How far over or under the water the ground at the waterline is (metres): the stones lie there.
pub const WATERLINE_HEIGHT: f32 = 0.35;

/// How a shore is: how much of it its reed beds cover and its stones (0 .. 1, [`AMOUNTS`]), how deep its reeds stand and how far up the
/// bank they grow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShoreSettings {
    pub reeds: f32,
    pub stones: f32,

    /// How many decals lie along a river's shore (muddy rocks over the waterline) and on its bed (mud under the water by its edge)
    /// (0 .. 1, [`AMOUNTS`]).
    pub decals: f32,
    pub bed_decals: f32,
    pub shallows: f32,
    pub wet_bank: f32,

    /// How many rapids a river has: clumps of rocks out on its water, splashing (0 .. 1, [`AMOUNTS`]).
    pub rapids: f32,
}

impl Default for ShoreSettings {
    fn default() -> Self {
        Self { reeds: 0.5, stones: 0.25, decals: 0.5, bed_decals: 0.5, shallows: 0.8, wet_bank: 2.5, rapids: 0.0 }
    }
}

/// The sizes (times the model's: the least and the most) of a water's own buildings, not its layers': a ford's end stones, the rapids'
/// rocks, a waterfall's rocks (across its lip and at its foot) and the rocks at a cliff bank's and a waterfall's ends. Written as their
/// buildings' scale: the game draws it with twdll's building scale (docs/plans/building_scale.md), so the editor gives the default (all
/// `1 1`) without it. A rock keeps its top where it was at size 1 (a rapids' rock over the water, a falls' rock over its lip).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FeatureSizes {
    pub ford_stones: (f32, f32),
    pub rapids: (f32, f32),
    pub falls_rocks: (f32, f32),
    pub end_rocks: (f32, f32),
}

impl Default for FeatureSizes {
    fn default() -> Self {
        Self { ford_stones: (1.0, 1.0), rapids: (1.0, 1.0), falls_rocks: (1.0, 1.0), end_rocks: (1.0, 1.0) }
    }
}

impl FeatureSizes {
    /// Each range's attribute in a shore biome's `<BIOME>` (`crate::biomes`), written only when not `1 1`.
    pub const ATTRS: [&str; 4] = ["ford_stone_scale", "rapids_scale", "falls_rock_scale", "end_rock_scale"];

    /// The ranges in [`Self::ATTRS`]' order.
    #[must_use]
    pub fn ranges(&self) -> [(f32, f32); 4] {
        [self.ford_stones, self.rapids, self.falls_rocks, self.end_rocks]
    }

    pub fn ranges_mut(&mut self) -> [&mut (f32, f32); 4] {
        [&mut self.ford_stones, &mut self.rapids, &mut self.falls_rocks, &mut self.end_rocks]
    }
}

/// A size in a range for a number (0 .. 1): exactly 1 for `1 1`.
fn size_in((lo, hi): (f32, f32), n: f32) -> f32 {
    lo + (hi - lo) * n
}

/// The salt of the numbers the water's own buildings draw their sizes from (apart from those that place them: a size changes no place).
const SIZE_SALT: u64 = 0x5e1f_51e5;

/// The amounts a shore's reeds and stones can be set to, by name: how much of the shore they take (0 .. 1).
pub const AMOUNTS: [(&str, f32); 4] = [("none", 0.0), ("few", 0.25), ("some", 0.5), ("thick", 0.85)];

/// An amount by its name; none for an unknown one.
pub fn amount(name: &str) -> Option<f32> {
    AMOUNTS.iter().find(|a| a.0 == name.trim()).map(|a| a.1)
}

impl ShoreSettings {
    /// The settings of amounts of reeds and stones ([`AMOUNTS`]).
    pub fn of(reeds: f32, stones: f32) -> Self {
        Self { reeds, stones, decals: 0.0, bed_decals: 0.0, ..Self::default() }
    }

    /// With decals along the shore and on the bed ([`AMOUNTS`]).
    pub fn with_decals(self, decals: f32, bed_decals: f32) -> Self {
        Self { decals, bed_decals, ..self }
    }

    /// With rapids ([`AMOUNTS`]).
    pub fn with_rapids(self, rapids: f32) -> Self {
        Self { rapids, ..self }
    }
}

/// A water a shore runs along.
#[derive(Clone, Debug, PartialEq)]
pub enum Water {
    /// A river: its middle line's samples (x, z), the water's height there and its half width; its fords' held stretches (where each
    /// starts and ends along it, metres); its cliff banks; its stretches whose shore is not the river's (its points' own settings).
    River {
        line: Vec<[f32; 2]>,
        water: Vec<f32>,
        half: Vec<f32>,
        fords: Vec<crate::river_bed::Ford>,
        cliffs: Vec<crate::river_bed::CliffBank>,
        stretches: Vec<ShoreStretch>,
    },

    /// A lake: its outline (x, z), its water's height and its cliff banks (along its outline's walk, `crate::river_bed::lake_walk`).
    Lake { outline: Vec<[f32; 2]>, water: f32, cliffs: Vec<crate::river_bed::LakeCliff> },

    /// A sea's coast (docs/plans/shore_biomes.md, step 7): its coastline, traced on the ground at the sea's level (walked with the sea on
    /// its right, as a lake's outline).
    Coast(std::sync::Arc<crate::coast::Coastline>),
}

/// How far up from a coast's waterline its shore reaches and how far out to sea (metres): the kit's coast tiles' rocks and decals lie
/// 17 m either side of it (`~/wce_re/scratch/coast_survey`).
pub const COAST_REACH: f32 = 24.0;
pub const COAST_DEEP: f32 = 24.0;

/// A stretch of a river (metres along its line) whose shore has its own settings (a river point's, from halfway to the point before to
/// halfway to the one after).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShoreStretch {
    pub from: f32,
    pub to: f32,
    pub settings: ShoreSettings,
}

/// How far a stretch's settings blend into its neighbours' over its ends (metres, half each side): the shore changes over a few metres,
/// not at a line.
pub const STRETCH_BLEND: f32 = 10.0;

impl ShoreSettings {
    /// These amounts moved `w` of the way to `o`'s (0 .. 1; the reach of the water's edge kept).
    fn towards(self, o: &Self, w: f32) -> Self {
        let l = |a: f32, b: f32| a + (b - a) * w;
        Self {
            reeds: l(self.reeds, o.reeds),
            stones: l(self.stones, o.stones),
            decals: l(self.decals, o.decals),
            bed_decals: l(self.bed_decals, o.bed_decals),
            rapids: l(self.rapids, o.rapids),
            ..self
        }
    }
}

impl Water {
    /// The shore's settings `along` a river: the river's (`s`), or a stretch's of its own, blended over [`STRETCH_BLEND`] at its ends;
    /// a lake's, `s`.
    #[must_use]
    pub fn settings_at(&self, along: f32, s: &ShoreSettings) -> ShoreSettings {
        let Self::River { stretches, .. } = self else { return *s };
        let mut out = *s;
        for st in stretches {
            let inside = (along - st.from).min(st.to - along);
            let w = ((inside + STRETCH_BLEND * 0.5) / STRETCH_BLEND).clamp(0.0, 1.0);
            if w > 0.0 {
                let delta = s.towards(&st.settings, w);
                out = Self::add_delta(out, s, &delta);
            }
        }

        out
    }

    /// `out` plus how far `to` is from `base` (each stretch's share added: two meeting halfway give their mean).
    fn add_delta(out: ShoreSettings, base: &ShoreSettings, to: &ShoreSettings) -> ShoreSettings {
        ShoreSettings {
            reeds: out.reeds + to.reeds - base.reeds,
            stones: out.stones + to.stones - base.stones,
            decals: out.decals + to.decals - base.decals,
            bed_decals: out.bed_decals + to.bed_decals - base.bed_decals,
            rapids: out.rapids + to.rapids - base.rapids,
            ..out
        }
    }

    /// The water's edge from a place: how far outside it (negative: inside), the water's height at the nearest place, how far along a
    /// river that place is and where across it (-1 at one edge of the water, 1 at the other; NaN for a lake).
    fn edge(&self, x: f32, z: f32) -> (f32, f32, f32, f32) {
        match self {
            Water::River { line, water, half, .. } => {
                let mut best = (f32::INFINITY, 0.0, f32::NAN, f32::NAN);
                let mut along = 0.0;
                for i in 0..line.len().saturating_sub(1) {
                    let (a, b) = (line[i], line[i + 1]);
                    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
                    let l2 = dx * dx + dz * dz;
                    let t = if l2 > 1e-9 { (((x - a[0]) * dx + (z - a[1]) * dz) / l2).clamp(0.0, 1.0) } else { 0.0 };
                    let h = half[i] + (half[i + 1] - half[i]) * t;
                    let r = (x - a[0] - dx * t).hypot(z - a[1] - dz * t);
                    let d = r - h;
                    if d < best.0 {
                        let side = if dx * (z - a[1]) - dz * (x - a[0]) < 0.0 { -1.0 } else { 1.0 };
                        best = (d, water[i] + (water[i + 1] - water[i]) * t, along + l2.sqrt() * t, side * r / h.max(1e-6));
                    }

                    along += l2.sqrt();
                }

                best
            }

            Water::Lake { outline, water, .. } => {
                let n = outline.len();
                let (mut inside, mut near) = (false, f32::INFINITY);
                for i in 0..n {
                    let (a, b) = (outline[i], outline[(i + n - 1) % n]);
                    if (a[1] > z) != (b[1] > z) && x < (b[0] - a[0]) * (z - a[1]) / (b[1] - a[1]) + a[0] {
                        inside = !inside;
                    }

                    near = near.min(segment_distance([x, z], a, b));
                }

                (if inside { -near } else { near }, *water, f32::NAN, f32::NAN)
            }

            Water::Coast(c) => (c.edge(x, z), c.level, f32::NAN, f32::NAN),
        }
    }

    /// Its bounds (x0, z0, x1, z1), grown by `m` metres.
    fn bounds(&self, m: f32) -> Option<[f32; 4]> {
        if let Water::Coast(c) = self {
            return c.bounds(m);
        }

        let pts: Box<dyn Iterator<Item = ([f32; 2], f32)>> = match self {
            Water::River { line, half, .. } => Box::new(line.iter().copied().zip(half.iter().copied())),
            Water::Lake { outline, .. } => Box::new(outline.iter().map(|&p| (p, 0.0))),
            Water::Coast(_) => return None,
        };
        pts.map(|(p, h)| [p[0] - h - m, p[1] - h - m, p[0] + h + m, p[1] + h + m])
            .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
    }
}

/// A reed or a stone laid: its key, its place (x, y on the ground, z), its scale and its turn (degrees).
pub use crate::placing::Placed;

/// A shore's reeds and stones.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shore {
    pub reeds: Vec<Placed>,
    pub stones: Vec<Placed>,

    /// The splashes over a ford's edges (the table's `splash`, at the water's height).
    pub splashes: Vec<Placed>,

    /// Along a river's banks (not at its fords): decals over the seam of water and land (their `scale`: their size, metres), and now and
    /// then a long flat rock or a low ground mound laid along the bank (buildings).
    pub decals: Vec<Placed>,
    pub bank_pieces: Vec<Placed>,

    /// A river's cliff banks' pieces (buildings, freeform at their height), each tilted along the bank where its face falls at its ends.
    pub cliffs: Vec<CliffPiece>,

    /// A river's rapids: rocks out on its water (buildings, freeform at their height), and a splash on each one's upstream side (the
    /// table's `splash`, at the water's height).
    pub rapids: Vec<Placed>,
    pub rapid_splashes: Vec<Placed>,

    /// A river's waterfalls ([`falls_pieces`]): their curtains and their pools' splashes (effects, at their heights).
    pub falls: Vec<Placed>,
}

/// A cliff bank's piece: where it goes, and its up (x, y, z, of length 1; straight up but along its ends' ramps, where it leans along
/// the bank with its face's top).
#[derive(Clone, Debug, PartialEq)]
pub struct CliffPiece {
    pub placed: Placed,
    pub up: [f32; 3],
}

/// What stands over a shore, seen from above (world metres): a building's footprint (its model's bounds, turned and scaled: four corners
/// in order round it) or a road's deck (its centre line and half its width).
#[derive(Clone, Debug, PartialEq)]
pub enum Cover {
    Quad([[f32; 2]; 4]),
    Band { line: Vec<[f32; 2]>, half: f32 },
}

/// How far round a bridge's footprint its shore's reeds, stones and rocks are taken away (metres): their own size, so that none pokes
/// through its deck or its ramps.
pub const BRIDGE_MARGIN: f32 = 2.0;

impl Cover {
    /// Whether a place is under it, or within `margin` of its edge.
    #[must_use]
    pub fn covers(&self, x: f32, z: f32, margin: f32) -> bool {
        match self {
            Self::Quad(q) => {
                // Inside: on the same side of every edge (either winding).
                let side = |a: [f32; 2], b: [f32; 2]| (b[0] - a[0]) * (z - a[1]) - (b[1] - a[1]) * (x - a[0]);
                let s = [side(q[0], q[1]), side(q[1], q[2]), side(q[2], q[3]), side(q[3], q[0])];
                let inside = s.iter().all(|&v| v >= 0.0) || s.iter().all(|&v| v <= 0.0);
                inside || (0..4).any(|i| segment_distance([x, z], q[i], q[(i + 1) % 4]) <= margin)
            }

            Self::Band { line, half } => match line.as_slice() {
                [] => false,
                [p] => (x - p[0]).hypot(z - p[1]) <= half + margin,
                _ => line.windows(2).any(|w| segment_distance([x, z], w[0], w[1]) <= half + margin),
            },
        }
    }
}

impl Shore {
    /// Takes away its reeds (and lilies), stones and bank rocks and mounds under what covers it (`margin` round each): a bridge over the
    /// water, which they would poke through. Its decals (flat on the ground) and its fords' splashes (on the water) stay.
    pub fn clear_under(&mut self, covers: &[Cover], margin: f32) {
        if covers.is_empty() {
            return;
        }

        let clear = |list: &mut Vec<Placed>| list.retain(|p| !covers.iter().any(|c| c.covers(p.x, p.z, margin)));
        clear(&mut self.reeds);
        clear(&mut self.stones);
        clear(&mut self.bank_pieces);
        clear(&mut self.rapids);
        clear(&mut self.rapid_splashes);
    }

    /// Its reeds, stones, decals and bank pieces round waterfalls taken away (`round`: each falls' place and how far, metres): its
    /// curtain, its rocks and its pool are the falls'.
    pub fn clear_round(&mut self, round: &[([f32; 2], f32)]) {
        let near = |p: &Placed| round.iter().any(|(c, r)| (p.x - c[0]).hypot(p.z - c[1]) < *r);
        for list in [&mut self.reeds, &mut self.stones, &mut self.decals, &mut self.bank_pieces, &mut self.rapids, &mut self.rapid_splashes]
        {
            list.retain(|p| !near(p));
        }

        self.cliffs.retain(|c| !near(&c.placed));
    }
}

/// A river's waterfall, for its pieces: where (x, z), the way downstream, the water's width, the lip's and the foot's water (metres).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FallsSpot {
    pub at: [f32; 2],
    pub dir: [f32; 2],
    pub width: f32,
    pub lip: f32,
    pub foot: f32,
}

impl FallsSpot {
    /// How far round it the shore is the falls' own (metres): the water's width, the pool's.
    #[must_use]
    pub fn reach(&self) -> f32 {
        (self.width * 0.75).max((self.lip - self.foot) * 1.2).max(5.0)
    }
}

/// How far apart a falls' curtains and its pool's splashes are across the water, a metre of their scale (metres): as the editor draws
/// them, a curtain (`campaign_vfx_waterfall`) is a column some 1.3 m wide a unit of scale, a splash some 3.2 m; so they overlap into
/// one sheet (at 6 m and 9.6 m apart at scale 2 they stood apart: user, 2026-12-02).
const CURTAIN_STEP: f32 = 1.1;
const FALLS_SPLASH_STEP: f32 = 2.5;
const FALLS_MIST_STEP: f32 = 12.0;
const WHITE_WATER_STEP: f32 = 7.0;
const LIP_ROCK_STEP: f32 = 7.0;

/// How far apart across the lip a rock breaking the curtain may stand (metres) and how many of those places have one (spread evenly,
/// each moved a little), and how far either
/// side of it the curtain is cut (metres): the water falling in several sheets, not one even one (user, 2026-12-02).
const LIP_BREAK_STEP: f32 = 6.5;
const LIP_BREAK_SHARE: f32 = 0.75;
const LIP_BREAK_GAP: f32 = 2.8;

/// How big a falls' curtains and splashes are (their effects' scale) for its drop (metres): bigger than the game's own (user,
/// 2026-12-02), more so the higher it falls.
#[must_use]
pub fn falls_scale(drop: f32) -> f32 {
    (1.0 + drop / 4.0).clamp(1.5, 3.0)
}

/// A waterfall's pieces (docs/plans/shore_biomes.md, step 8), across the water:
/// - its curtains at the lip (the table's `falls`), as big as [`falls_scale`] and overlapping, turned with their fall (the effect's +z)
///   downstream; broken here and there by a rock across the lip (the rapids' rocks), the curtain cut either side of it;
/// - its pool's splashes at the foot (`falls_splash`), two staggered rows, and its mist (`falls_mist`) over the pool;
/// - broken rock at its foot under the curtain (the rapids' rocks, their tops a metre over the pool), splashing (`falls_rock_splash`);
/// - white water past the pool (the fords' `splash`);
/// - a rock at each end of the lip on the banks (`cliff_ends`) and one either side of the pool.
///
/// Where a building or a road stands (`blocked`), nothing; no effect where the ground stands over its water. The rocks' sizes:
/// `sizes`' falls rocks and end rocks.
#[must_use]
pub fn falls_pieces(
    f: &FallsSpot,
    keys: &ShoreKeys,
    sizes: &FeatureSizes,
    height: &dyn Fn(f32, f32) -> f32,
    blocked: &dyn Fn(f32, f32) -> bool,
    seed: u64,
) -> Shore {
    let mut out = Shore::default();
    let [dx, dz] = f.dir;
    // Across: the left of downstream.
    let (ax, az) = (-dz, dx);
    let place = |along: f32, across: f32| (f.at[0] + dx * along + ax * across, f.at[1] + dz * along + az * across);
    // An effect's x across the water and its +z downstream (the yaw turns x to (cos, -sin), z to (sin, cos)): its x along the right
    // of downstream. Its x along the left put the curtain's fall upstream (user, 2026-12-02).
    let fall_yaw = -(-dx).atan2(dz).to_degrees();
    let drop = (f.lip - f.foot).max(0.0);
    let scale = falls_scale(drop);
    let half = f.width * 0.5;
    let n = |step: f32| ((f.width / step).ceil() as i32).max(1);
    let row = |count: i32| (0..count).map(move |k| -half + f.width * (k as f32 + 0.5) / count as f32);
    let [r0, r1, r2, r3] = cell_numbers(seed ^ 0x7a11_5eed, (f.at[0] * 4.0) as i64, (f.at[1] * 4.0) as i64);
    let pick = |list: &[String], k: usize| list.get(k % list.len().max(1)).cloned();
    let mut fx = vec![];
    let mut effect = |key: Option<String>, (x, z): (f32, f32), y: f32, scale: f32| {
        // Not on a bank over its water.
        if let (false, true, Some(key)) = (blocked(x, z), height(x, z) <= y + 0.3, key) {
            fx.push(Placed { key, x, y, z, scale, yaw: fall_yaw });
        }
    };

    // Rocks across the lip breaking its curtain, now and then: standing from the pool to a little over the lip (the shortest rapids'
    // rock that reaches, else the tallest), the curtain cut either side of each.
    let mut breaks = vec![];
    if !keys.rapids.is_empty() && f.width > 2.0 * LIP_BREAK_STEP * 0.5 {
        let tall = |r: &&RapidRock| r.top >= drop + 1.5;
        let reach = keys.rapids.iter().filter(tall).min_by(|a, b| a.top.total_cmp(&b.top));
        let tallest = keys.rapids.iter().max_by(|a, b| a.top.total_cmp(&b.top));
        // As many as three in four places a step apart would have, spread evenly over the lip but by its banks (the curtain's ends
        // are the banks' rocks'), each moved a little: taking some places only bunched them (user, 2026-12-02).
        let inner = half - LIP_BREAK_GAP;
        let count = if inner > 0.0 { ((2.0 * inner / LIP_BREAK_STEP) * LIP_BREAK_SHARE).round().max(1.0) as i32 } else { 0 };
        for k in 0..count {
            let [a, b, c, d] = cell_numbers(seed ^ 0x0b5e_a7e5, i64::from(k), (f.at[1] * 4.0) as i64);
            let gap = 2.0 * inner / count as f32;
            let off = -inner + gap * (k as f32 + 0.5) + (b - 0.5) * gap * 0.3;
            let Some(r) = reach.or(tallest).filter(|_| keys.rapids.len() == 1 || d < 0.75).or(tallest) else { break };
            let (x, z) = place(0.3 + 0.6 * c, off);
            if !blocked(x, z) {
                let scale = size_in(sizes.falls_rocks, a);
                let y = f.lip + 0.8 + 1.2 * c - r.top * scale;
                out.rapids.push(Placed { key: r.key.clone(), x, y, z, scale, yaw: 360.0 * d });
                breaks.push(off);
            }
        }
    }

    for (k, off) in row(n(CURTAIN_STEP * scale)).enumerate() {
        if breaks.iter().all(|b| (off - b).abs() >= LIP_BREAK_GAP) {
            effect(pick(&keys.falls, k), place(0.5, off), f.lip, scale);
        }
    }

    // The pool: two rows of splashes, the second between the first's, and its mist.
    let out_to = (drop * 0.3 + 1.0).min(f.reach() * 0.6);
    let splash_step = FALLS_SPLASH_STEP * scale;
    for (k, off) in row(n(splash_step)).enumerate() {
        effect(pick(&keys.falls_splash, k), place(out_to, off), f.foot, scale);
    }

    for (k, off) in row(n(splash_step).saturating_sub(1).max(1)).enumerate() {
        effect(pick(&keys.falls_splash, k + 1), place(out_to + 2.0 * scale, off), f.foot, scale * 0.8);
    }

    for (k, off) in row(n(FALLS_MIST_STEP)).enumerate() {
        effect(pick(&keys.falls_mist, k), place(out_to + 1.0, off), f.foot, 1.0);
    }

    // White water where the pool runs out into the river.
    let white = out_to + 4.0 * scale + 2.0;
    for (k, off) in row(n(WHITE_WATER_STEP)).enumerate() {
        let [a, _, c, _] = cell_numbers(seed ^ 0x3b17_e0a7, k as i64, (f.at[1] * 4.0) as i64);
        let key = (!keys.splash.is_empty()).then_some(keys.splash.clone());
        effect(key, place(white + 3.0 * a, off + (c - 0.5) * 2.0), f.foot, 1.0);
    }

    // Broken rock at its foot: rapids' rocks along it under the curtain, every few metres (gaps where the number says), their tops a
    // metre over the pool's water (over the lip's, they walled the curtain off seen from downstream); the water splashing on them.
    if !keys.rapids.is_empty() {
        for (k, off) in row(n(LIP_ROCK_STEP)).enumerate() {
            let [a, b, c, e] = cell_numbers(seed ^ 0x1ed6_e5a1, k as i64, (f.at[0] * 4.0) as i64);
            if a < 0.45 {
                continue;
            }

            let r = &keys.rapids[(b * keys.rapids.len() as f32) as usize % keys.rapids.len()];
            let (x, z) = place(1.0 + 1.5 * c, off + (c - 0.5) * 2.0);
            if !blocked(x, z) {
                let scale = size_in(sizes.falls_rocks, e);
                let y = f.foot + 0.6 + 0.6 * c - r.top * scale;
                out.rapids.push(Placed { key: r.key.clone(), x, y, z, scale, yaw: 360.0 * b });
                effect(pick(&keys.falls_rock_splash, k), (x, z), f.foot, 1.0);
            }
        }
    }

    // A rock at each end of the lip, on the bank; one either side of the pool.
    for (i, (along, across)) in
        [(0.0, half + 1.5), (0.0, -half - 1.5), (out_to + 2.0, half * 0.9 + 1.0), (out_to + 2.0, -half * 0.9 - 1.0)].into_iter().enumerate()
    {
        let (x, z) = place(along, across);
        let Some(key) = pick(&keys.cliff_ends, i + (r0 * 7.0) as usize) else { break };
        if !blocked(x, z) {
            let yaw = 360.0 * [r0, r1, r2, r3][i];
            let [n, ..] = cell_numbers(seed ^ SIZE_SALT, (f.at[0] * 4.0) as i64, i as i64);
            let scale = size_in(sizes.end_rocks, n);
            out.bank_pieces.push(Placed { key, x, y: height(x, z) - 0.6 * scale, z, scale, yaw });
        }
    }

    out.falls = fx;
    out
}

/// How far apart along a bank its dressing is looked for (metres).
const BANK_STEP: f32 = 4.0;

/// How far apart a ford's splashes are across the river, and how far its edge's stones reach either side of it (metres).
const SPLASH_STEP: f32 = 8.0;

/// How far in from the water's edge, and how far past a ford's ends along the river at least (half its length when more), its banks are
/// kept clear of stones (metres): units step in and out of it there, its shallow ramp too.
const FORD_BANK_MARGIN: f32 = 6.0;

/// How far across the river (of its half width) a ford's end lines reach: short of its sides, where units step on and off it.
const FORD_LINE_REACH: f32 = 0.75;
const FORD_EDGE: f32 = 1.0;

/// Steps of a range by a stride (`step_by` for floats).
trait StepByF32 {
    fn step_by_f32(self, step: f32) -> Vec<f32>;
}

impl StepByF32 for std::ops::Range<f32> {
    fn step_by_f32(self, step: f32) -> Vec<f32> {
        let mut out = vec![];
        let mut v = self.start;
        while v < self.end {
            out.push(v);
            v += step;
        }

        out
    }
}

/// A river's middle line at a distance along it: the place and the direction there.
fn at_along(line: &[[f32; 2]], half: &[f32], along: f32) -> Option<([f32; 2], [f32; 2], f32)> {
    let mut walked = 0.0;
    for i in 0..line.len().saturating_sub(1) {
        let (a, b) = (line[i], line[i + 1]);
        let l = (b[0] - a[0]).hypot(b[1] - a[1]);
        if l > 1e-6 && walked + l >= along {
            let t = ((along - walked) / l).clamp(0.0, 1.0);
            let dir = [(b[0] - a[0]) / l, (b[1] - a[1]) / l];
            return Some(([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], dir, half[i] + (half[i + 1] - half[i]) * t));
        }

        walked += l;
    }

    None
}

/// How far apart a cliff bank's pieces are along it at most (metres; the kit's pieces are 18 m long, its settlements chain them about
/// 11.3 m apart, overlapping), and how far over the water their middle stands (their foot 2 m under it, their top 4.15 m over: the foot
/// under the water, the top just over the ground raised behind them, [`crate::river_bed::CLIFF_TOP`]); how far past the water's edge:
/// [`crate::river_bed::CLIFF_PIECE_OUT`].
pub const CLIFF_STEP: f32 = 11.5;
pub const CLIFF_PIECE_LIFT: f32 = 1.0;

/// Whether a place is on a river's cliff bank: on its side (`u`, or a side: its sign), within its stretch, from a few metres out on the
/// water (`edge`, metres past the water's drawn edge; the waterline, at the cliff's face, is some metres inside it) up.
fn on_cliff(water: &Water, along: f32, u: f32, edge: f32) -> bool {
    let Water::River { cliffs, .. } = water else { return false };
    f64::from(edge) > crate::river_bed::CLIFF_FOOT - crate::river_bed::CLIFF_FRONT_BAND
        && cliffs.iter().any(|c| (u > 0.0) == (c.side > 0.0) && f64::from(along) >= c.from - 2.0 && f64::from(along) <= c.to + 2.0)
}

/// A cliff bank's pieces: as many as cover its stretch [`CLIFF_STEP`] apart at most along the bank's own line (the outer bank of a bend
/// is longer than the river's middle line: spaced along that, they parted there), evenly, each along the bank there with its face to the
/// water, its key by the seed. Along its ends' ramps ([`crate::river_bed::CliffBank::face`]) each sinks and leans with the face's top
/// over its length. Where the bank's line folds (its side the inside of a bend tighter than its offset) its folded part is left out:
/// pieces piled up there, turned every way.
#[must_use]
pub fn cliff_pieces(
    line: &[[f32; 2]],
    water: &[f32],
    half: &[f32],
    c: &crate::river_bed::CliffBank,
    keys: &[String],
    seed: u64,
) -> Vec<CliffPiece> {
    if keys.is_empty() {
        return vec![];
    }

    let top = crate::river_bed::CLIFF_TOP as f32;
    let mut out = vec![];
    for (k, p) in cliff_slabs(line, water, half, c).into_iter().enumerate() {
        // Its long side (x) along the bank, its face (-z) to the water.
        let yaw = -p.dir[1].atan2(p.dir[0]).to_degrees() + if c.side > 0.0 { CLIFF_FACE_TURN } else { CLIFF_FACE_TURN + 180.0 };
        // It stands at the middle of its face's top at its two ends, leaning from one to the other.
        let slope = (p.h[1] - p.h[0]) / (2.0 * CLIFF_PIECE_HALF);
        let u = [-p.dir[0] * slope, 1.0, -p.dir[1] * slope];
        let ul = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt();
        let [r, ..] = cell_numbers(seed ^ 0xc11f_f000, k as i64, 0);
        let key = pick(keys, (r * keys.len() as f32) as usize);
        let y = p.level + CLIFF_PIECE_LIFT - top + (p.h[0] + p.h[1]) * 0.5;
        out.push(CliffPiece {
            placed: Placed { key: key.to_owned(), x: p.at[0], y, z: p.at[1], scale: 1.0, yaw },
            up: [u[0] / ul, u[1] / ul, u[2] / ul],
        });
    }

    out
}

/// A cliff piece as it is laid: its middle, its way along the bank (of length 1, as the river runs), the water there, its two ends'
/// places along the river and its face's top there (metres over the water).
struct CliffSlab {
    at: [f32; 2],
    dir: [f32; 2],
    level: f32,
    along: [f32; 2],
    h: [f32; 2],
}

/// A cliff bank's pieces as they are laid: as many as cover its stretch [`CLIFF_STEP`] apart at most along the bank's own line,
/// evenly, each standing at its face's top ([`crate::river_bed::CliffBank::face`]) at its two ends.
fn cliff_slabs(line: &[[f32; 2]], water: &[f32], half: &[f32], c: &crate::river_bed::CliffBank) -> Vec<CliffSlab> {
    let Some((bank, bank_length)) = cliff_bank_line(line, water, half, c) else { return vec![] };
    let top = crate::river_bed::CLIFF_TOP as f32;
    let n = (bank_length / CLIFF_STEP).ceil().max(1.0) as usize;
    let mut out = vec![];
    for k in 0..n {
        let at = bank_length * (k as f32 + 0.5) / n as f32;
        let (q, i, level, _) = bank_at(&bank, at);
        // The bank's way there, a few metres either side.
        let (j0, j1) = (i.saturating_sub(3), (i + 2).min(bank.len() - 1));
        let dir = [bank[j1].0[0] - bank[j0].0[0], bank[j1].0[1] - bank[j0].0[1]];
        let l = dir[0].hypot(dir[1]).max(1e-6);
        // Its ends along the river: past the bank line's ends, on as far as they reach.
        let end = |s: f32| {
            let want = at + s * CLIFF_PIECE_HALF;
            let (.., a) = bank_at(&bank, want);
            a + (want - want.clamp(0.0, bank_length))
        };
        let along = [end(-1.0), end(1.0)];
        let h = along.map(|a| top * c.face(f64::from(a)) as f32);
        out.push(CliffSlab { at: q, dir: [dir[0] / l, dir[1] / l], level, along, h });
    }

    out
}

/// A cliff bank's pieces' tops along the river: each piece's two ends' places along it and how much of the cliff's top they stand at
/// (0 .. 1), as [`cliff_pieces`] lays them (whatever pieces a game has): the ground behind is raised to them
/// ([`crate::river_bed::CliffShape`]).
#[must_use]
pub fn cliff_spans(line: &[[f32; 2]], half: &[f32], c: &crate::river_bed::CliffBank) -> Vec<[f64; 4]> {
    let water = vec![0.0; line.len()];
    let top = crate::river_bed::CLIFF_TOP;
    cliff_slabs(line, &water, half, c)
        .into_iter()
        .map(|p| [f64::from(p.along[0]), f64::from(p.along[1]), f64::from(p.h[0]) / top, f64::from(p.h[1]) / top])
        .collect()
}

/// Half a cliff piece's length (metres; the kit's are 18 m long).
const CLIFF_PIECE_HALF: f32 = 9.0;

/// A cliff bank's rocks at its ends, off its pieces' line (not the water's drawn edge: past a cliff's end a river may run wider than it
/// is drawn), where its face has fallen to half its height along its ramp (past that it is too low to show, and rocks at its very end
/// stood off by themselves): one at its face's foot, one on the bank a little further on (over where its face meets the bank and the
/// raised land's shoulder starts), a little sunk into the ground, none in open water; their keys and turns by the seed. `height`: the
/// ground's.
#[must_use]
pub fn cliff_end_rocks(
    line: &[[f32; 2]],
    water: &[f32],
    half: &[f32],
    c: &crate::river_bed::CliffBank,
    keys: &[String],
    sizes: (f32, f32),
    height: &dyn Fn(f32, f32) -> f32,
    seed: u64,
) -> Vec<Placed> {
    let mut out = vec![];
    let Some((bank, bank_length)) = cliff_bank_line(line, water, half, c) else { return out };
    if keys.is_empty() {
        return out;
    }

    let length = line.windows(2).map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])).sum::<f32>();
    let side = if c.side > 0.0 { 1.0f32 } else { -1.0 };
    for (end, (tip, outward)) in [(0.0f32, -1.0f32), (bank_length, 1.0)].into_iter().enumerate() {
        // Not at a river's own ends (the tile's edge, or where it meets another).
        let (.., along) = bank_at(&bank, tip);
        if along <= 0.5 || along >= length - 0.5 {
            continue;
        }

        // Where its face is half its height, in from this end.
        let half_up = |b: &([f32; 2], f32, f32, f32)| c.face(f64::from(b.3)) >= 0.5;
        let at = if outward < 0.0 { bank.iter().find(|b| half_up(b)) } else { bank.iter().rev().find(|b| half_up(b)) }.map_or(tip, |b| b.1);
        let (_, _, level, _) = bank_at(&bank, at);

        // The bank's way at its end (as the river runs), and to the water from it.
        let (p, ..) = bank_at(&bank, at);
        let (q, ..) = bank_at(&bank, at - outward * 4.0);
        let l = (p[0] - q[0]).hypot(p[1] - q[1]).max(1e-6);
        let way = [(p[0] - q[0]) / l * outward, (p[1] - q[1]) / l * outward];
        let to_water = [way[1] * side, -way[0] * side];
        // (how far past its end along its way, how far to the water)
        for (n, (past, wet)) in
            [(CLIFF_END_ROCK_ALONG[0], CLIFF_END_ROCK_OUT[0]), (CLIFF_END_ROCK_ALONG[1], CLIFF_END_ROCK_OUT[1])].into_iter().enumerate()
        {
            let s = past * outward;
            let (x, z) = (p[0] + way[0] * s + to_water[0] * wet, p[1] + way[1] * s + to_water[1] * wet);
            let ground = height(x, z);
            if ground < level - CLIFF_END_ROCK_DEEPEST {
                continue;
            }

            let [a, b, c, _] = cell_numbers(seed ^ 0xc11f_e4d0, end as i64, n as i64);
            let key = pick(keys, (a * keys.len() as f32) as usize);
            let scale = size_in(sizes, c);
            out.push(Placed { key: key.to_owned(), x, y: ground - CLIFF_END_ROCK_SINK * scale, z, scale, yaw: 360.0 * b });
        }
    }

    out
}

/// Where a cliff bank's end rocks go from where its face is half its height (metres): how far on along the bank (negative: back along it) and
/// how far towards the water (negative: inland), the one at its face's foot and the one on the bank; how deep under the water the
/// ground may be for one (deeper: open water, none); how deep they sink (the kit's rocks are 5 to 6 m tall, their middle 2 m over their
/// foot).
const CLIFF_END_ROCK_ALONG: [f32; 2] = [0.0, 6.0];
const CLIFF_END_ROCK_OUT: [f32; 2] = [3.0, -3.0];
const CLIFF_END_ROCK_DEEPEST: f32 = 2.0;
const CLIFF_END_ROCK_SINK: f32 = 0.3;

/// How far apart along a river its rapids are looked for (metres), how likely a look makes a clump at the thickest (by a coarse noise
/// along it, so that they gather in stretches), how far its rocks keep from the water's drawn edges and from a ford's ends (metres).
const RAPID_STEP: f32 = 8.0;
const RAPID_CHANCE: f32 = 0.45;
const RAPID_EDGE: f32 = 6.0;
const RAPID_FORD: f32 = 12.0;

/// A river's rapids: along it every [`RAPID_STEP`], where its settings there have them, now and then a rock or a clump of two to four
/// across its water (a place across it by the seed), each sunk to stand 0.6 to 2 m out of the water (its table's top), turned by the
/// seed, a splash on its upstream side; none by a ford, nor where `blocked` says.
fn rapids(
    out: &mut Shore,
    water: &Water,
    s: &ShoreSettings,
    keys: &ShoreKeys,
    sizes: (f32, f32),
    blocked: &dyn Fn(f32, f32) -> bool,
    seed: u64,
) {
    let Water::River { line, water: levels, half, fords, .. } = water else { return };
    if keys.rapids.is_empty() || line.len() < 2 {
        return;
    }

    let length = line.windows(2).map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])).sum::<f32>();
    let mut along = RAPID_STEP * 0.5;
    let mut k = 0i64;
    while along < length {
        let here = along;
        along += RAPID_STEP;
        k += 1;
        let amount = water.settings_at(here, s).rapids;
        let by_ford = fords.iter().any(|f| {
            let (s0, s1) = f.ends(0.0);
            f64::from(here) >= s0 - f64::from(RAPID_FORD) && f64::from(here) <= s1 + f64::from(RAPID_FORD)
        });
        let [a, b, c, d] = cell_numbers(seed ^ 0x7a91_d5e3, k, 50);
        let gather = noise(seed ^ 0x51ab_93e1, here, 0.0, 40.0);
        if amount <= 0.0 || by_ford || a >= amount * RAPID_CHANCE * (0.3 + gather) {
            continue;
        }

        let Some((p, dir, h)) = at_along(line, half, here) else { continue };
        let reach = (h - RAPID_EDGE).max(0.0);
        let level = level_along(line, levels, here);
        let across = (b * 2.0 - 1.0) * reach;
        let count = if c < 0.45 { 1 } else { 2 + (d * 3.0) as i64 };
        let river_yaw = -dir[1].atan2(dir[0]).to_degrees();
        for j in 0..count {
            let [e1, e2, e3, e4] = cell_numbers(seed ^ 0x3d4f_1b27, k, 60 + j);
            let (angle, dist) = (e1 * std::f32::consts::TAU, if count == 1 { 0.0 } else { 2.5 + 4.5 * e2 });
            let off = (across + angle.sin() * dist).clamp(-reach, reach);
            let ahead = angle.cos() * dist;
            let (x, z) = (p[0] + dir[0] * ahead - dir[1] * off, p[1] + dir[1] * ahead + dir[0] * off);
            if blocked(x, z) {
                continue;
            }

            let rock = &keys.rapids[((e4 * 977.0) as usize) % keys.rapids.len()];
            let [size, ..] = cell_numbers(seed ^ SIZE_SALT, k, 60 + j);
            let scale = size_in(sizes, size);
            let y = level - rock.top * scale + 0.6 + 1.4 * e3;
            out.rapids.push(Placed { key: rock.key.clone(), x, y, z, scale, yaw: 360.0 * e4 });
            if !keys.splash.trim().is_empty() {
                out.rapid_splashes.push(Placed {
                    key: keys.splash.clone(),
                    x: x - dir[0] * 2.5,
                    y: level,
                    z: z - dir[1] * 2.5,
                    scale: 1.0,
                    yaw: river_yaw,
                });
            }
        }
    }
}

/// A cliff bank's line, where its pieces' middles go: its places a metre along the river apart (where, how far along the bank, the water
/// there, how far along the river), the folded ones left out (nearer another part of the river than its offset); its length.
#[allow(clippy::type_complexity)]
fn cliff_bank_line(
    line: &[[f32; 2]],
    water: &[f32],
    half: &[f32],
    c: &crate::river_bed::CliffBank,
) -> Option<(Vec<([f32; 2], f32, f32, f32)>, f32)> {
    if line.len() < 2 {
        return None;
    }

    let length = line.windows(2).map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])).sum::<f32>();
    let (from, to) = ((c.from as f32).max(0.0), (c.to as f32).min(length));
    if to <= from {
        return None;
    }

    let side = if c.side > 0.0 { 1.0f32 } else { -1.0 };
    let steps = (to - from).ceil().max(1.0) as usize;
    let mut bank: Vec<([f32; 2], f32, f32, f32)> = vec![];
    for k in 0..=steps {
        let along = from + (to - from) * k as f32 / steps as f32;
        let Some((p, dir, h)) = at_along(line, half, along) else { continue };
        // To the side (the left of the way the river runs: (-dz, dx)).
        let off = h + crate::river_bed::CLIFF_PIECE_OUT as f32;
        let r = off * side;
        let q = [p[0] - dir[1] * r, p[1] + dir[0] * r];
        let nearest = line.windows(2).map(|w| segment_distance(q, w[0], w[1])).fold(f32::INFINITY, f32::min);
        if nearest < off - 0.5 {
            continue;
        }

        // Nor where it runs back against the river (a loop round a kink of its line, as far from it as its offset).
        if let Some(&(b, ..)) = bank.last()
            && (q[0] - b[0]) * dir[0] + (q[1] - b[1]) * dir[1] <= 0.0
        {
            continue;
        }

        let walked = bank.last().map_or(0.0, |&(b, w, ..)| w + (q[0] - b[0]).hypot(q[1] - b[1]));
        bank.push((q, walked, level_along(line, water, along), along));
    }

    let length = bank.last()?.1;
    (bank.len() >= 2).then_some((bank, length))
}

/// A place `at` metres along a cliff bank's line (clamped to it): where, the index of the sample past it, the water and how far along
/// the river.
fn bank_at(bank: &[([f32; 2], f32, f32, f32)], at: f32) -> ([f32; 2], usize, f32, f32) {
    let i = bank.iter().position(|b| b.1 >= at).unwrap_or(bank.len() - 1).max(1);
    let ((a, wa, la, aa), (b, wb, lb, ab)) = (bank[i - 1], bank[i]);
    let t = ((at - wa) / (wb - wa).max(1e-6)).clamp(0.0, 1.0);
    ([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], i, la + (lb - la) * t, aa + (ab - aa) * t)
}

/// The turn (degrees) that puts a cliff piece's face to the water on a river's left bank, with its long side along the river.
const CLIFF_FACE_TURN: f32 = 0.0;

/// The water's height `along` metres along a river's line.
fn level_along(line: &[[f32; 2]], water: &[f32], along: f32) -> f32 {
    let mut walked = 0.0;
    for i in 0..line.len().saturating_sub(1) {
        let l = (line[i + 1][0] - line[i][0]).hypot(line[i + 1][1] - line[i][1]);
        if l > 1e-6 && walked + l >= along {
            let t = ((along - walked) / l).clamp(0.0, 1.0);
            return water[i] + (water[i + 1] - water[i]) * t;
        }

        walked += l;
    }

    water.last().copied().unwrap_or(0.0)
}

/// Reeds a square metre inside a bed, at its heart.
const BED_DENSITY: f32 = 2.4;

/// How big the beds and the stones' runs are (metres across), and how much of a bed's edge thins out (of the noise's range).
const BED_SIZE: f32 = 9.0;
const STONE_RUN: f32 = 6.0;
const BED_EDGE: f32 = 0.12;

/// The shore layers of a water (`crate::layers`; docs/plans/shore_biomes.md, step 3), from the table's keys and the shore's reach
/// (`s`: its shallows and wet bank), sharing the grid's places in this order (the first that lays takes a place):
///
/// - **reeds**: beds where a noise is over the threshold the amount sets, thinning over their edge and up the bank, each bed mostly one
///   kind; in the shallows and on the wet bank;
/// - **lilies**: a few patches out on the water;
/// - **stones**: along the waterline in runs (none where units leave a ford);
/// - **bank stones**: now and then a bigger one on the bank;
///
/// then walked along a river's banks: **shore decals** over the waterline, **bed decals** in clumps under the water by it, now and then a
/// **bank rock** or a **mound** along the bank (none by a ford). Their buckets: `reeds`, `stones`, `decals`, `bank`.
#[must_use]
pub fn shore_layers(keys: &ShoreKeys, s: &ShoreSettings) -> Vec<Layer> {
    let reach = s.wet_bank.max(WATERLINE).max(4.0);
    let grid = |draw: Draw, density: f32, edge: Span, depth: Span, over: Span| Grid {
        salt: 0,
        draw,
        density,
        by_amount: false,
        edge,
        depth,
        over,
        clump: None,
        thin: None,
        band: None,
        spacing: 0.0,
        pick: Pick::Index(Num::D),
        size: Size::ONE,
        yaw: Num::D,
        stand: Stand::Ground(0.0),
        blocked_takes: false,
        off_ford_banks: false,
        clear_of: None,
        slope: None,
    };
    let layer = |name: &str, bucket: &str, kind: Kind, group: Group, keys: &[String], place: Place| Layer {
        name: name.to_owned(),
        bucket: bucket.to_owned(),
        kind,
        group,
        keys: Props { set: String::new(), keys: keys.to_vec() },
        place,
    };
    let edge = |salt: u64, ids: [i64; 2], chance: Chance, offset: Offset, shape: Shape, pick: Pick| Edge {
        salt,
        ids,
        chance,
        offset,
        shape,
        pick,
        off_fords: true,
    };
    let chance = |num: Num, draw: Draw, factor: f32| Chance { num, draw, factor, cap: None, noise: None };
    let from_edge = |base: f32, num_frac: f32, num: Num| Offset { waterline: false, base, size_frac: 0.0, num_frac, num };

    let reeds = Grid {
        clump: Some(Clump { salt: 0, size: BED_SIZE, base: 1.0, factor: 1.0, soft: BED_EDGE, ford: Some(0.3) }),
        thin: Some(s.wet_bank),
        pick: Pick::Kinds { salt: 0x2545_f491, size: BED_SIZE * 1.6, keep: 0.85, num: Num::D, stride: 97.0 },
        size: Size { base: 0.85, spread: 0.4, num: Num::D },
        blocked_takes: true,
        ..grid(Draw::Low, BED_DENSITY, Span::at_most(s.wet_bank), Span::at_most(s.shallows), Span::at_most(1.0))
    };
    let lilies = Grid {
        clump: Some(Clump { salt: 0x7f4a_7c15, size: BED_SIZE * 0.7, base: 1.0, factor: 0.35, soft: 0.0, ford: None }),
        size: Size { base: 0.8, spread: 0.4, num: Num::C },
        stand: Stand::Water,
        ..grid(Draw::Low, 0.5, Span::under(-1.0), Span::over(0.3, Some(LILY_DEPTH)), Span::ANY)
    };
    let stones = Grid {
        clump: Some(Clump { salt: 0x1234_5678, size: STONE_RUN, base: 0.85, factor: 0.7, soft: 0.0, ford: None }),
        size: Size { base: 0.8, spread: 0.5, num: Num::F },
        stand: Stand::Ground(0.05),
        off_ford_banks: true,
        ..grid(Draw::High, 2.0, Span::closed(-6.0, WATERLINE), Span::closed(-WATERLINE_HEIGHT, WATERLINE_HEIGHT), Span::ANY)
    };
    let bank_stones = Grid {
        by_amount: true,
        size: Size { base: 0.8, spread: 0.6, num: Num::F },
        stand: Stand::Ground(0.1),
        off_ford_banks: true,
        ..grid(Draw::High, 0.02, Span::over(WATERLINE, Some(reach)), Span::ANY, Span::at_most(1.5))
    };
    let decals = edge(
        0x6c07_8965,
        [1, 2],
        Chance { cap: Some(1.0), ..chance(Num::A, Draw::Low, 2.0) },
        Offset { waterline: true, base: 0.0, size_frac: 0.5, num_frac: 0.3, num: Num::B },
        Shape::Single { size: Size { base: 5.0, spread: 3.0, num: Num::D }, sink: 0.0, turn: Some((30.0, Num::B)) },
        Pick::Index(Num::C),
    );
    let bed = edge(
        0x1b87_3593,
        [3, 4],
        chance(Num::A, Draw::Low, 0.5),
        Offset { waterline: true, base: -2.0, size_frac: 0.0, num_frac: -1.5, num: Num::B },
        Shape::Clump { radius: 2.5 },
        Pick::Index(Num::A),
    );
    let rocks = edge(
        0x6c07_8965,
        [1, 2],
        Chance { noise: Some((0x2c1b_3c6d, 40.0, Span::over(0.62, None))), ..chance(Num::B, Draw::Low, 0.035) },
        from_edge(2.0, 2.0, Num::C),
        Shape::Single { size: Size { base: 0.85, spread: 0.4, num: Num::F }, sink: 0.6, turn: None },
        Pick::Stride(Num::C, 31.0),
    );
    let mounds = Edge {
        chance: Chance { noise: Some((0x2c1b_3c6d, 40.0, Span::under(0.3))), ..chance(Num::B, Draw::High, 0.02) },
        shape: Shape::Single { size: Size { base: 0.8, spread: 0.5, num: Num::F }, sink: 1.2, turn: None },
        ..rocks.clone()
    };

    vec![
        layer("reeds", "reeds", Kind::Vegetation, Group::Reeds, &keys.reeds, Place::Grid(reeds)),
        layer("lilies", "reeds", Kind::Vegetation, Group::Reeds, &keys.lilies, Place::Grid(lilies)),
        layer("stones", "stones", Kind::Building, Group::Stones, &keys.stones, Place::Grid(stones)),
        layer("bank stones", "stones", Kind::Building, Group::Stones, &keys.bank_stones, Place::Grid(bank_stones)),
        layer("shore decals", "decals", Kind::Decal, Group::Decals, &keys.shore_decals, Place::Edge(decals)),
        layer("bed decals", "decals", Kind::Decal, Group::BedDecals, &keys.bed_decals, Place::Edge(bed)),
        layer("bank rocks", "bank", Kind::Building, Group::Stones, &keys.bank_rocks, Place::Edge(rocks)),
        layer("mounds", "bank", Kind::Building, Group::Stones, &keys.bank_mounds, Place::Edge(mounds)),
    ]
}

/// The built-in shore biomes' names: a river's and a lake's (a water without one of its own takes its kind's), and a lake's sandy one.
pub const RIVER_SHORE: &str = "River shore";
pub const LAKE_SHORE: &str = "Lake shore";
pub const LAKE_BEACH: &str = "Lake beach";

/// How far from the water a built-in shore biome's texture rules reach (metres; the biome's `edge`).
pub const SHORE_TEXTURE_REACH: f32 = 12.0;

/// The built-in shore biomes, from the shores' table ([`keys`]): a river's and a lake's ([`shore_layers`] with the default reach), and
/// a lake's beach ([`beach_layers`], a sand texture along the water).
#[must_use]
pub fn shore_presets() -> Vec<crate::biomes::Biome> {
    let layers = shore_layers(keys(), &ShoreSettings::default());
    let biome = |name: &str, layers: Vec<Layer>, edge: f32, rules: Vec<crate::texture_rules::Rule>| crate::biomes::Biome {
        name: name.to_owned(),
        shore: true,
        layers,
        tree_density: 0.0,
        undergrowth_density: 0.0,
        exclude_water: false,
        edge,
        rules,
        ..crate::biomes::Biome::default()
    };
    let sand = crate::texture_rules::Rule {
        name: "Beach sand".to_owned(),
        group: "sand|mud".to_owned(),
        variation: 0.0,
        strength: 0.9,
        ..crate::texture_rules::Rule::default()
    };
    vec![
        biome(RIVER_SHORE, layers.clone(), SHORE_TEXTURE_REACH, vec![]),
        biome(LAKE_SHORE, lake_layers(&layers), SHORE_TEXTURE_REACH, vec![]),
        biome(LAKE_BEACH, beach_layers(&layers), BEACH_REACH, vec![sand]),
    ]
    .into_iter()
    .chain(coast_presets())
    .collect()
}

/// A lake's layers, from a river's shore's ([`shore_layers`]): still water, so bigger reed beds standing deeper (to 1 m), many more and
/// larger lily patches further out (to 2.5 m deep), about half the waterline's stones (no current washes its banks bare), half the
/// muddy rock decals over the waterline and half again as many mud clumps under it.
#[must_use]
pub fn lake_layers(shore: &[Layer]) -> Vec<Layer> {
    let mut out = shore.to_vec();
    for l in &mut out {
        match (l.name.as_str(), &mut l.place) {
            ("reeds", Place::Grid(g)) => {
                g.depth = Span::at_most(1.0);
                if let Some(c) = &mut g.clump {
                    c.size = BED_SIZE * 1.5;
                }
            }
            ("lilies", Place::Grid(g)) => {
                g.density = 0.8;
                g.depth = Span::over(0.3, Some(2.5));
                if let Some(c) = &mut g.clump {
                    c.factor = 0.9;
                    c.size = BED_SIZE * 1.2;
                }
            }
            ("stones", Place::Grid(g)) => {
                if let Some(c) = &mut g.clump {
                    c.factor = 0.35;
                }
            }
            ("shore decals", Place::Edge(e)) => e.chance.factor *= 0.5,
            ("bed decals", Place::Edge(e)) => e.chance.factor *= 1.5,
            _ => {}
        }
    }

    out
}

/// How far from the water a beach's sand reaches (metres).
pub const BEACH_REACH: f32 = 8.0;

/// A beach's layers, from a shore's ([`shore_layers`]): few reeds and lilies (their beds taking a third as much of the shore), a wider
/// band of small stones along the waterline (shingle: from 2 m out on the water to 3 m up the beach, in long runs), the shore's decals
/// twice as often, no mounds.
#[must_use]
pub fn beach_layers(shore: &[Layer]) -> Vec<Layer> {
    let mut out = vec![];
    for l in shore {
        let mut l = l.clone();
        match (l.name.as_str(), &mut l.place) {
            ("reeds" | "lilies", Place::Grid(g)) => {
                if let Some(c) = &mut g.clump {
                    c.factor *= 0.35;
                }
            }
            ("stones", Place::Grid(g)) => {
                g.density = 0.8;
                g.edge = Span::closed(-2.0, 3.0);
                g.depth = Span::closed(-0.6, 0.6);
                if let Some(c) = &mut g.clump {
                    c.base = 0.95;
                    c.factor = 0.9;
                    c.size = STONE_RUN * 2.0;
                }
            }
            ("shore decals", Place::Edge(e)) => e.chance.factor *= 2.0,
            ("mounds", _) => continue,
            _ => {}
        }

        out.push(l);
    }

    out
}

/// The built-in coast biomes (docs/plans/shore_biomes.md, step 7): the kit's landing beaches' and rocky coasts' (from the survey of its
/// `sea_coast` and `sea_coast_landing` tiles: `~/wce_re/scratch/coast_survey`), and a shingle beach and a marsh made of the same pieces.
pub const SANDY_BEACH: &str = "Sandy beach";
pub const ROCKY_COAST: &str = "Rocky coast";
pub const SHINGLE_BEACH: &str = "Shingle beach";
pub const MARSH_COAST: &str = "Marsh coast";

/// The coast biomes' names, in the Tile panel's order.
pub const COAST_PRESETS: [&str; 4] = [SANDY_BEACH, ROCKY_COAST, SHINGLE_BEACH, MARSH_COAST];

/// How far up a coast's beach its sand reaches (metres; the kit's: most of the ground's texture to 10 m, half of it at 15).
pub const COAST_SAND_REACH: f32 = 14.0;

/// A coast preset's layers (`name`: one of [`COAST_PRESETS`]), from the table's coast lists (a game without them: its river's stones
/// and decals). The kit's coasts, per 100 m of coastline: on a landing beach, six 24 m beach decals along the water 2 to 10 m out and a
/// few stone clumps; on a rocky coast, two beach decals, some 25 rocks and 30 small ones from 17 m out to 18 m up (the small ones in
/// clumps), 30 dirt decals over the same band and a rock decal or so up the beach.
#[must_use]
pub fn coast_layers(keys: &ShoreKeys, name: &str) -> Vec<Layer> {
    let or = |list: &[String], instead: &[String]| if list.is_empty() { instead.to_vec() } else { list.to_vec() };
    let rocks = or(&keys.coast_rocks, &keys.bank_stones);
    let stones = or(&keys.coast_stones, &keys.stones);
    let dirt = or(&keys.coast_decals, &keys.bed_decals);
    let rock_decals = or(&keys.coast_rock_decals, &keys.shore_decals);
    let grid = |salt: u64, density: f32, edge: Span| Grid {
        salt,
        draw: Draw::Low,
        density,
        by_amount: true,
        edge,
        depth: Span::ANY,
        over: Span::ANY,
        clump: None,
        thin: None,
        band: None,
        spacing: 0.0,
        pick: Pick::Index(Num::D),
        size: Size::ONE,
        yaw: Num::C,
        stand: Stand::Ground(0.0),
        blocked_takes: false,
        off_ford_banks: false,
        clear_of: None,
        slope: None,
    };
    let layer = |name: &str, bucket: &str, kind: Kind, group: Group, keys: &[String], place: Place| Layer {
        name: name.to_owned(),
        bucket: bucket.to_owned(),
        kind,
        group,
        keys: Props { set: String::new(), keys: keys.to_vec() },
        place,
    };
    // Along the coast: the beach under the water (turned along it, a little either way), and rock decals up the beach.
    let beach = |factor: f32| Edge {
        salt: 0x51ed_270b,
        ids: [21, 22],
        chance: Chance { num: Num::A, draw: Draw::Low, factor, cap: Some(1.0), noise: None },
        offset: Offset { waterline: false, base: -9.5, size_frac: 0.0, num_frac: 8.0, num: Num::B },
        shape: Shape::Single { size: Size { base: 24.0, spread: 0.0, num: Num::D }, sink: 0.0, turn: Some((10.0, Num::C)) },
        pick: Pick::Index(Num::D),
        off_fords: false,
    };
    let rock_decal = |factor: f32| Edge {
        salt: 0x2f6b_3a19,
        ids: [23, 24],
        chance: Chance { num: Num::A, draw: Draw::Low, factor, cap: Some(1.0), noise: None },
        offset: Offset { waterline: false, base: -2.0, size_frac: 0.0, num_frac: 20.0, num: Num::B },
        shape: Shape::Single { size: Size { base: 5.0, spread: 10.0, num: Num::C }, sink: 0.0, turn: Some((360.0, Num::E)) },
        pick: Pick::Index(Num::D),
        off_fords: false,
    };
    // Rocks from the shallows up the beach (sunk a little: they lie in the sand), in clusters some 30 m across with open beach between
    // (the kit's: a cluster or two along a tile's 256 m, outlined by a no-go region); small ones in and round the same clusters.
    const CLUSTERS: u64 = 0x6a09_e667;
    let big = |density: f32| Grid {
        clump: Some(Clump { salt: CLUSTERS, size: 30.0, base: 0.85, factor: 0.5, soft: 0.08, ford: None }),
        by_amount: false,
        spacing: 3.0,
        size: Size { base: 0.8, spread: 0.5, num: Num::E },
        stand: Stand::Ground(0.3),
        ..grid(0x6a09_e667, density, Span::closed(-17.0, 18.0))
    };
    let small = |density: f32, edge: Span, run: f32, base: f32| Grid {
        clump: Some(Clump { salt: CLUSTERS, size: run, base, factor: 0.5, soft: 0.1, ford: None }),
        by_amount: false,
        size: Size { base: 0.8, spread: 0.6, num: Num::E },
        stand: Stand::Ground(0.1),
        ..grid(0xbb67_ae85, density, edge)
    };
    let dirt_grid =
        |density: f32| Grid { size: Size { base: 4.0, spread: 0.0, num: Num::D }, ..grid(0xa54f_f53a, density, Span::closed(-13.0, 17.0)) };

    let beach_stones = |density: f32| Grid {
        clump: Some(Clump { salt: 0x510e_527f, size: 4.0, base: 0.95, factor: 0.5, soft: 0.05, ford: None }),
        by_amount: false,
        size: Size { base: 0.8, spread: 0.5, num: Num::E },
        ..grid(0x9b05_688c, density, Span::closed(-10.0, 8.0))
    };

    let mut out = vec![];
    match name {
        SANDY_BEACH => {
            out.push(layer("beach decals", "decals", Kind::Decal, Group::Decals, &keys.beach_decals, Place::Edge(beach(0.48))));
            let beachrocks = rock_decals.iter().filter(|k| k.contains("beachrocks")).cloned().collect::<Vec<_>>();
            let beachrocks = if beachrocks.is_empty() { rock_decals.clone() } else { beachrocks };
            let r = Edge {
                shape: Shape::Single { size: Size { base: 5.0, spread: 0.0, num: Num::C }, sink: 0.0, turn: Some((360.0, Num::E)) },
                ..rock_decal(0.12)
            };
            out.push(layer("rock decals", "decals", Kind::Decal, Group::Decals, &beachrocks, Place::Edge(r)));
            out.push(layer("beach stones", "reeds", Kind::Vegetation, Group::Stones, &keys.beach_stones, Place::Grid(beach_stones(0.05))));
        }

        ROCKY_COAST => {
            out.push(layer("beach decals", "decals", Kind::Decal, Group::Decals, &keys.beach_decals, Place::Edge(beach(0.2))));
            out.push(layer("rocks", "stones", Kind::Building, Group::Stones, &rocks, Place::Grid(big(0.035))));
            out.push(layer(
                "small rocks",
                "stones",
                Kind::Building,
                Group::Stones,
                &stones,
                Place::Grid(small(0.05, Span::closed(-12.0, 14.0), 30.0, 0.8)),
            ));
            out.push(layer("dirt decals", "decals", Kind::Decal, Group::BedDecals, &dirt, Place::Grid(dirt_grid(0.02))));
            out.push(layer("rock decals", "decals", Kind::Decal, Group::Decals, &rock_decals, Place::Edge(rock_decal(0.08))));
        }

        SHINGLE_BEACH => {
            out.push(layer("beach decals", "decals", Kind::Decal, Group::Decals, &keys.beach_decals, Place::Edge(beach(0.3))));
            // Pebbles and small rocks thick along the waterline, in long runs, from 3 m out to 5 m up.
            let shingle = Grid {
                clump: Some(Clump { salt: 0x3c6e_f372, size: 14.0, base: 0.8, factor: 0.9, soft: 0.1, ford: None }),
                ..small(0.6, Span::closed(-3.0, 5.0), 14.0, 0.9)
            };
            let mut pebbles = keys.stones.clone();
            pebbles.extend(stones.iter().cloned());
            out.push(layer("shingle", "stones", Kind::Building, Group::Stones, &pebbles, Place::Grid(shingle)));
            out.push(layer("rocks", "stones", Kind::Building, Group::Stones, &rocks, Place::Grid(big(0.004))));
        }

        MARSH_COAST => {
            // Reed beds in the shallows and on the wet beach, mud under the water, a few small rocks.
            let reeds = Grid {
                clump: Some(Clump { salt: 0x1f83_d9ab, size: BED_SIZE * 1.5, base: 1.0, factor: 1.0, soft: BED_EDGE, ford: None }),
                by_amount: false,
                pick: Pick::Kinds { salt: 0x2545_f491, size: BED_SIZE * 1.6, keep: 0.85, num: Num::D, stride: 97.0 },
                size: Size { base: 0.85, spread: 0.4, num: Num::D },
                blocked_takes: true,
                depth: Span::at_most(0.8),
                ..grid(0x5be0_cd19, BED_DENSITY, Span::closed(-8.0, 4.0))
            };
            out.push(layer("reeds", "reeds", Kind::Vegetation, Group::Reeds, &keys.reeds, Place::Grid(reeds)));
            let mud = Grid { depth: Span::over(0.0, None), ..dirt_grid(0.03) };
            out.push(layer("mud decals", "decals", Kind::Decal, Group::BedDecals, &keys.bed_decals, Place::Grid(mud)));
            out.push(layer(
                "small rocks",
                "stones",
                Kind::Building,
                Group::Stones,
                &stones,
                Place::Grid(small(0.02, Span::closed(-4.0, 6.0), 8.0, 0.9)),
            ));
        }

        _ => {}
    }

    out
}

/// The coast biomes ([`COAST_PRESETS`], [`coast_layers`]) and their texture: sand up the beach (mud on a marsh's).
#[must_use]
pub fn coast_presets() -> Vec<crate::biomes::Biome> {
    let rule = |name: &str, group: &str, strength: f32| crate::texture_rules::Rule {
        name: name.to_owned(),
        group: group.to_owned(),
        variation: 0.0,
        strength,
        ..crate::texture_rules::Rule::default()
    };
    COAST_PRESETS
        .iter()
        .map(|&name| {
            let rules = match name {
                MARSH_COAST => vec![rule("Marsh mud", "mud|sand", 0.8)],
                SHINGLE_BEACH => vec![rule("Shingle", "sand|mud", 0.7)],
                _ => vec![rule("Beach sand", "sand|mud", 0.9)],
            };
            crate::biomes::Biome {
                name: name.to_owned(),
                shore: true,
                layers: coast_layers(keys(), name),
                tree_density: 0.0,
                undergrowth_density: 0.0,
                exclude_water: false,
                edge: COAST_SAND_REACH,
                rules,
                ..crate::biomes::Biome::default()
            }
        })
        .collect()
}

impl Region for Water {
    fn bounds(&self, grow: f32) -> Option<[f32; 4]> {
        Water::bounds(self, grow)
    }

    fn here(&self, x: f32, z: f32) -> Here {
        let (edge, level, along, across) = self.edge(x, z);
        Here { edge, level, along, across }
    }

    /// A river's middle line every `step` metres from half a step in; a lake's outline so, walked with its water on the right (out of it
    /// to the left, the side its stations lay on).
    fn stations(&self, step: f32) -> Vec<Station> {
        let (line, half) = match self {
            // Each of its lines walked so, the land on their left.
            Water::Coast(c) => {
                return c.stations(step).into_iter().map(|(k, along, p, dir)| Station { k, along, at: Some((p, dir, 0.0)) }).collect();
            }

            Water::River { line, half, .. } => (line.clone(), half.clone()),
            Water::Lake { outline, .. } => {
                if outline.len() < 3 {
                    return vec![];
                }

                // Counter-clockwise (x right, z up): its inside is on the left; walked the other way round. Closed.
                let area2 = (0..outline.len())
                    .map(|i| {
                        let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
                        a[0] * b[1] - b[0] * a[1]
                    })
                    .sum::<f32>();
                let mut line = outline.clone();
                if area2 > 0.0 {
                    line.reverse();
                }

                line.push(line[0]);
                let half = vec![0.0; line.len()];
                (line, half)
            }
        };
        let (line, half) = (&line, &half);
        let length = line.windows(2).map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])).sum::<f32>();
        let mut out = vec![];
        let (mut along, mut k) = (step * 0.5, 0i64);
        while along < length {
            out.push(Station { k, along, at: at_along(line, half, along) });
            along += step;
            k += 1;
        }

        out
    }

    fn sides(&self) -> &[f32] {
        match self {
            Water::River { .. } => &[-1.0, 1.0],
            Water::Lake { .. } | Water::Coast(_) => &[1.0],
        }
    }
}

/// A water's own things, not layers: a river's fords (their ends' stones, their banks kept clear, their floors' clumps) and cliff banks
/// (nothing of the shore's at their face); the grid's reach (`reach` out of the water, 12 m into it but on a ford).
struct WaterFeatures<'a> {
    water: &'a Water,
    lake: Option<LakeCliffs>,
    s: &'a ShoreSettings,
    keys: &'a ShoreKeys,
    sizes: &'a FeatureSizes,
    height: &'a dyn Fn(f32, f32) -> f32,
    blocked: &'a dyn Fn(f32, f32) -> bool,
    seed: u64,
    reach: f32,

    /// How far out on the water the grid lays (metres): 12 on a river or a lake, [`COAST_DEEP`] at sea.
    deep: f32,
}

impl WaterFeatures<'_> {
    fn fords(&self) -> &[crate::river_bed::Ford] {
        if let Water::River { fords, .. } = self.water { fords } else { &[] }
    }

    /// Whether a place is on a lake's cliff bank, as a river's ([`on_cliff`]): within a stretch (2 m past its ends), from a few metres
    /// out on the water up.
    fn on_lake_cliff(&self, x: f32, z: f32, edge: f32) -> bool {
        let Some((walk, length, cliffs)) = &self.lake else { return false };
        if f64::from(edge) <= crate::river_bed::CLIFF_FOOT - crate::river_bed::CLIFF_FRONT_BAND {
            return false;
        }

        let (along, _) = crate::river_bed::walk_place(walk, f64::from(x), f64::from(z));
        cliffs.iter().any(|c| c.holds(along, *length, 2.0))
    }
}

/// A lake's walk ([`crate::river_bed::lake_walk`]), its length and its cliff banks, when it has any.
type LakeCliffs = (Vec<[f64; 2]>, f64, Vec<crate::river_bed::LakeCliff>);

fn lake_cliffs(water: &Water) -> Option<LakeCliffs> {
    let Water::Lake { outline, cliffs, .. } = water else { return None };
    if cliffs.is_empty() {
        return None;
    }

    let walk = crate::river_bed::lake_walk(&outline.iter().map(|p| [f64::from(p[0]), f64::from(p[1])]).collect::<Vec<_>>());
    let length = crate::river_bed::walk_length(&walk);
    Some((walk, length, cliffs.clone()))
}

/// A lake's cliff banks' pieces and end rocks, as a river's ([`cliff_pieces`], [`cliff_end_rocks`]) along its outline's walk: for each
/// bank, the walk started halfway round from it (so that it lies within the walk, its ends where they are); all round, from anywhere,
/// past both ends (no ramps, no end rocks).
fn lake_cliff_pieces(
    out: &mut Shore,
    lake: &LakeCliffs,
    level: f32,
    keys: &ShoreKeys,
    sizes: &FeatureSizes,
    height: &dyn Fn(f32, f32) -> f32,
    seed: u64,
) {
    let (walk, length, cliffs) = lake;
    for (n, c) in cliffs.iter().enumerate() {
        let seed = seed ^ (n as u64).wrapping_mul(0x9e37_79b9);
        let (start, bank) = if c.whole {
            (
                0.0,
                crate::river_bed::CliffBank {
                    from: -crate::river_bed::CLIFF_RAMP * 2.0,
                    to: length + crate::river_bed::CLIFF_RAMP * 2.0,
                    side: 1.0,
                },
            )
        } else {
            let span = (c.to - c.from).clamp(0.0, *length);
            let start = c.from - (length - span) * 0.5;
            (start, crate::river_bed::CliffBank { from: c.from - start, to: c.from - start + span, side: 1.0 })
        };
        let line = crate::river_bed::rotate_walk(walk, start).iter().map(|p| [p[0] as f32, p[1] as f32]).collect::<Vec<_>>();
        let water = vec![level; line.len()];
        let half = vec![0.0; line.len()];
        out.cliffs.extend(cliff_pieces(&line, &water, &half, &bank, &keys.cliffs, seed));
        out.bank_pieces.extend(cliff_end_rocks(&line, &water, &half, &bank, &keys.cliff_ends, sizes.end_rocks, height, seed));
    }
}

impl Features for WaterFeatures<'_> {
    fn cell(&self, c: &Cell) -> Option<Flags> {
        let (edge, along, u) = (c.here.edge, c.here.along, c.here.across);
        let in_water = edge <= 0.5;
        let fords = self.fords();
        let ends = |f: &crate::river_bed::Ford| {
            let (a, b) = f.ends(f64::from(u));
            (a as f32, b as f32)
        };
        // A ford: across its river, the stretch held shallow, and its two curved ends (where it slopes down to the deep water).
        let on_ford = in_water
            && fords.iter().any(|f| {
                let (s0, s1) = ends(f);
                along >= s0 - FORD_EDGE && along <= s1 + FORD_EDGE
            });

        // Inside a river or a lake further than a lily floats from its edge (but on a ford), or out past the bank: nothing.
        if edge > self.reach || (edge < -self.deep && !on_ford) {
            return None;
        }

        // A cliff bank: its face stands at the water, nothing of the shore's under or over it.
        if on_cliff(self.water, along, u, edge) || self.on_lake_cliff(c.x, c.z, edge) {
            return None;
        }

        // A ford, bank to bank, and its banks past its ends: no stones but its ends' lines (units walk in and out of it from the banks,
        // and its floor is all shallow enough for the waterline's stones). Past its ends too, where its ramp is still shallow enough to
        // wade: half its length (6 m at least).
        let ford_bank = fords.iter().any(|f| {
            let (s0, s1) = ends(f);
            let margin = FORD_BANK_MARGIN.max(f.length as f32 * 0.5);
            along >= s0 - margin && along <= s1 + margin
        });
        Some(Flags { on_ford, ford_bank, near_ford: false })
    }

    /// A ford's ends lined with small stones (gaps here and there), so that it shows where it is, whatever the shore's stones; not near
    /// its sides, where units step on and off it.
    fn take(&self, c: &Cell, g: f32, _flags: &Flags, out: &mut Vec<Item>) -> bool {
        let (edge, along, u) = (c.here.edge, c.here.along, c.here.across);
        let ford_edge = edge <= 0.5
            && self.fords().iter().any(|f| {
                let (s0, s1) = f.ends(f64::from(u));
                let (s0, s1) = (s0 as f32, s1 as f32);
                (along - s0).abs() <= FORD_EDGE || (along - s1).abs() <= FORD_EDGE
            });
        if !(ford_edge && u.abs() <= FORD_LINE_REACH) {
            return false;
        }

        let [a, b, cc, d] = c.n;
        let gaps = noise(self.seed ^ 0x0f0e_d0c1, c.x, c.z, 3.0);
        if gaps > 0.3 && a < 2.0 * (CELL * CELL) && !(self.blocked)(c.x, c.z) {
            let key = pick(&self.keys.ford_stones, (d * 61.0) as usize);
            let scale = size_in(self.sizes.ford_stones, b);
            let placed = Placed { key: key.to_owned(), x: c.x, y: g - 0.05 * scale, z: c.z, scale, yaw: 360.0 * cc };
            out.push(Item { bucket: "stones".to_owned(), placed });
        }

        true
    }

    /// A river's banks: none at a cliff bank's; by a ford (its banks clear past its ends) or not.
    fn station(&self, along: f32, side: f32) -> Option<Flags> {
        let near_ford = self.fords().iter().any(|f| {
            let (s0, s1) = f.ends(f64::from(side));
            let margin = f64::from(FORD_BANK_MARGIN).max(f.length * 0.5);
            f64::from(along) >= s0 - margin && f64::from(along) <= s1 + margin
        });
        let lake_cliff =
            self.lake.as_ref().is_some_and(|(_, length, cliffs)| cliffs.iter().any(|c| c.holds(f64::from(along), *length, 2.0)));
        (!on_cliff(self.water, along, side, 0.0) && !lake_cliff).then_some(Flags { near_ford, ..Flags::default() })
    }

    /// A ford's floor: clumps of mud and dirt over it (its water is shallow: the bed shows there most).
    fn after_station(&self, st: &Station, out: &mut Vec<Item>) {
        let Water::River { line, half, .. } = self.water else { return };
        let s = self.water.settings_at(st.along, self.s);
        let k = st.k;
        if s.bed_decals > 0.0
            && let Some((p, dir, h)) = at_along(line, half, st.along)
        {
            let across = (-h + 3.0..h - 3.0).step_by_f32(6.0);
            for (n, off) in across.into_iter().enumerate() {
                let [a, b, ..] = cell_numbers(self.seed ^ 0x3c6e_f372, k, 10 + n as i64);
                let off = off + 3.0 * (b - 0.5);
                let (x, z) = (p[0] - dir[1] * off, p[1] + dir[0] * off);
                let (_, _, al, u) = self.water.edge(x, z);
                let on_floor = self.fords().iter().any(|f| {
                    let (s0, s1) = f.ends(f64::from(u));
                    f64::from(al) >= s0 && f64::from(al) <= s1
                });
                if on_floor && a < s.bed_decals * 0.9 {
                    let id = (k, 10 + n as i64);
                    crate::layers::clump(out, "decals", x, z, 3.5, id, &self.keys.bed_decals, self.height, self.blocked, self.seed);
                }
            }
        }
    }
}

/// The shore of a water: its shore layers ([`shore_layers`]) over a half-metre grid round it and along a river's banks, each place by the
/// ground there and its distance from the water's edge, off the places `blocked` says, then the river's own things (fords, cliff banks,
/// rapids). `height`: the ground's. Its buildings are at the model's size ([`at_model_size`]).
pub fn place(
    water: &Water,
    s: &ShoreSettings,
    keys: &ShoreKeys,
    height: &dyn Fn(f32, f32) -> f32,
    blocked: &dyn Fn(f32, f32) -> bool,
    seed: u64,
) -> Shore {
    let mut layers = shore_layers(keys, s);
    at_model_size(&mut layers);
    let layer_keys = layers.iter().map(|l| Keys::of_props(&l.keys, &[])).collect::<Vec<_>>();
    place_layers(water, s, keys, &FeatureSizes::default(), &layers, &layer_keys, height, blocked, seed)
}

/// Layers with their buildings at the model's size (`1 1`), as the game draws them without twdll's building scale
/// (docs/plans/building_scale.md): a building layer's sizes are for the game's non-vanilla features only.
pub fn at_model_size(layers: &mut [Layer]) {
    for l in layers.iter_mut().filter(|l| l.kind == Kind::Building) {
        match &mut l.place {
            Place::Grid(g) => g.size = Size::ONE,
            Place::Edge(Edge { shape: Shape::Single { size, .. }, .. }) => *size = Size::ONE,
            Place::Edge(_) => {}
        }
    }
}

/// [`place`] with the shore's layers given (a shore biome's) and their keys (`layer_keys`, resolved: [`Keys::of_props`]); `keys`: the
/// table's, for the river's own things (fords, cliffs, rapids), `sizes` their sizes (the biome's).
#[allow(clippy::too_many_arguments)]
pub fn place_layers(
    water: &Water,
    s: &ShoreSettings,
    keys: &ShoreKeys,
    sizes: &FeatureSizes,
    layers: &[Layer],
    layer_keys: &[Keys],
    height: &dyn Fn(f32, f32) -> f32,
    blocked: &dyn Fn(f32, f32) -> bool,
    seed: u64,
) -> Shore {
    let mut out = Shore::default();
    let coast = matches!(water, Water::Coast(_));
    let reach = if coast { COAST_REACH } else { s.wet_bank.max(WATERLINE).max(4.0) };
    let amounts = |along: f32| {
        let s = water.settings_at(along, s);
        let mut a = FULL;
        a[Group::Reeds as usize] = s.reeds;
        a[Group::Stones as usize] = s.stones;
        a[Group::Decals as usize] = s.decals;
        a[Group::BedDecals as usize] = s.bed_decals;
        a
    };
    let l = Lay { layers, keys: layer_keys, seed, height, blocked, amounts: &amounts, reach, step: BANK_STEP };
    let deep = if coast { COAST_DEEP } else { 12.0 };
    let features = WaterFeatures { water, lake: lake_cliffs(water), s, keys, sizes, height, blocked, seed, reach, deep };
    for item in lay(water, &features, &l) {
        match item.bucket.as_str() {
            "reeds" => out.reeds.push(item.placed),
            "stones" => out.stones.push(item.placed),
            "decals" => out.decals.push(item.placed),
            _ => out.bank_pieces.push(item.placed),
        }
    }

    // A lake's cliff banks' pieces.
    if let (Some(lake), Water::Lake { water: level, .. }) = (&features.lake, water) {
        lake_cliff_pieces(&mut out, lake, *level, keys, sizes, height, seed);
    }

    // The cliff banks' pieces.
    if let Water::River { line, water: levels, half, cliffs, .. } = water {
        for (n, c) in cliffs.iter().enumerate() {
            let seed = seed ^ (n as u64).wrapping_mul(0x9e37_79b9);
            out.cliffs.extend(cliff_pieces(line, levels, half, c, &keys.cliffs, seed));
            out.bank_pieces.extend(cliff_end_rocks(line, levels, half, c, &keys.cliff_ends, sizes.end_rocks, height, seed));
        }
    }

    // The rapids.
    if let Water::River { .. } = water {
        rapids(&mut out, water, s, keys, sizes.rapids, blocked, seed);
    }

    // The splashes: across each ford's two curved ends, every few metres, on the water.
    if let Water::River { line, half, fords, .. } = water {
        for f in fords {
            for end in [0, 1] {
                // The middle's place there, for the river's width.
                let mid = if end == 0 { f.ends(0.0).0 } else { f.ends(0.0).1 } as f32;
                let Some((_, _, h)) = at_along(line, half, mid) else { continue };
                let n = ((2.0 * (h - 2.0)) / SPLASH_STEP).floor().max(0.0) as i32;
                for k in 0..=n {
                    let off = -(n as f32) * SPLASH_STEP * 0.5 + k as f32 * SPLASH_STEP;
                    let ends = f.ends(f64::from(off / h.max(1e-6)));
                    let along = if end == 0 { ends.0 } else { ends.1 } as f32;
                    let Some((p, dir, _)) = at_along(line, half, along) else { continue };
                    // Across to the side `off` is on (the left of the river's direction positive, as `Water::edge` has it).
                    let (x, z) = (p[0] - dir[1] * off, p[1] + dir[0] * off);
                    let (_, level, ..) = water.edge(x, z);
                    if !blocked(x, z) {
                        let yaw = dir[1].atan2(dir[0]).to_degrees();
                        out.splashes.push(Placed { key: keys.splash.clone(), x, y: level, z, scale: 1.0, yaw });
                    }
                }
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A straight river along x at z 50, 10 m wide, its water at 0; the ground 2.4 m under it in the middle, rising 0.4 a metre to the
    /// sides (the water's edge at 6 m from the middle).
    fn river() -> (Water, impl Fn(f32, f32) -> f32) {
        let w = Water::River {
            line: vec![[0.0, 50.0], [200.0, 50.0]],
            water: vec![0.0, 0.0],
            half: vec![5.0, 5.0],
            fords: vec![],
            cliffs: vec![],
            stretches: vec![],
        };
        (w, |_: f32, z: f32| ((z - 50.0).abs() - 6.0) * 0.4)
    }

    #[test]
    fn reeds_stand_in_the_shallows_and_the_wet_bank_and_stones_on_the_waterline() {
        let (w, g) = river();
        let shore = place(&w, &ShoreSettings::of(0.85, 0.85), &ShoreKeys::default(), &g, &|_, _| false, 7);
        let reeds = shore.reeds.iter().filter(|r| ShoreKeys::default().reeds.contains(&r.key)).collect::<Vec<_>>();
        assert!(reeds.len() > 50 && !shore.stones.is_empty(), "{} reeds, {} stones", reeds.len(), shore.stones.len());
        for r in &reeds {
            assert!(-g(r.x, r.z) <= 0.8 + 1e-4, "no reed deeper than the shallows: {} at {}", -g(r.x, r.z), r.z);
            assert!((r.z - 50.0).abs() <= 5.0 + 2.5 + 0.01, "none far up the bank: {}", r.z);
            assert!((r.y - g(r.x, r.z)).abs() < 1e-4, "on the ground");
        }

        // The small stones where the ground meets the water (6 m from the middle).
        for st in shore.stones.iter().filter(|s| ShoreKeys::default().stones.contains(&s.key)) {
            assert!(g(st.x, st.z).abs() <= WATERLINE_HEIGHT + 1e-4, "on the waterline: {} at {}", g(st.x, st.z), st.z);
        }
    }

    #[test]
    fn a_fords_edges_are_lined_with_stones_and_splashes() {
        let ford = crate::river_bed::Ford { at: 100.0, length: 20.0, depth: 0.5 };
        let w = Water::River {
            line: vec![[0.0, 50.0], [200.0, 50.0]],
            water: vec![0.0, 0.0],
            half: vec![10.0, 10.0],
            fords: vec![ford],
            cliffs: vec![],
            stretches: vec![],
        };
        // Deep but at the ford (its held stretch, curved), a quarter metre there.
        let g = move |x: f32, z: f32| {
            let (s0, s1) = ford.ends(f64::from((z - 50.0) / 10.0));
            if f64::from(x) >= s0 && f64::from(x) <= s1 { -0.25 } else { -3.0 }
        };
        let shore = place(&w, &ShoreSettings::of(0.0, 0.0), &ShoreKeys::default(), &g, &|_, _| false, 5);
        assert!(shore.stones.len() > 20, "the edges lined whatever the shore's stones: {}", shore.stones.len());
        assert!(shore.stones.iter().all(|s| ShoreKeys::default().ford_stones.contains(&s.key)), "small ones");
        let on_end = |s: &Placed| {
            let (s0, s1) = ford.ends(f64::from((s.z - 50.0) / 10.0));
            (f64::from(s.x) - s0).abs() <= 1.01 || (f64::from(s.x) - s1).abs() <= 1.01
        };
        assert!(shore.stones.iter().all(on_end), "on its curved ends only");
        assert!(
            shore.stones.iter().all(|s| (s.z - 50.0).abs() <= 10.0 * FORD_LINE_REACH + 0.5),
            "none by its sides, where units step on and off"
        );
        let stony = place(&w, &ShoreSettings::of(0.0, 0.85), &ShoreKeys::default(), &g, &|_, _| false, 5);
        assert!(
            stony
                .stones
                .iter()
                .all(|s| ShoreKeys::default().ford_stones.contains(&s.key) || f64::from(s.x) < 80.5 || f64::from(s.x) > 119.5),
            "the shore's stones keep off the ford, bank to bank"
        );
        let (mid, side) = (ford.ends(0.0), ford.ends(1.0));
        assert!((mid.0 - side.0).abs() > 0.2 && (mid.1 - side.1).abs() > 0.2, "slightly curved, not straight across: {mid:?} {side:?}");
        assert!(shore.stones.iter().any(|s| (s.z - 50.0).abs() < 3.0), "across the river, its middle too");
        assert_eq!(
            shore.splashes.len(),
            2 * 3,
            "three across each edge: {:?}",
            shore.splashes.iter().map(|s| (s.x, s.z)).collect::<Vec<_>>()
        );
        assert!(shore.splashes.iter().all(|s| s.key == ShoreKeys::default().splash && s.y == 0.0));

        // Reeds may stand on it (its middle, shallow), never on the deep water beside it.
        let reedy = place(&w, &ShoreSettings::of(0.85, 0.0), &ShoreKeys::default(), &g, &|_, _| false, 5);
        assert!(reedy.reeds.iter().any(|r| (r.z - 50.0).abs() < 5.0), "on the ford");
        assert!(reedy.reeds.iter().all(|r| g(r.x, r.z) > -1.0), "not in the deep");
    }

    #[test]
    fn a_rivers_banks_take_decals_its_fords_bed_decals_and_now_and_then_a_rock_not_at_them() {
        let ford = crate::river_bed::Ford { at: 300.0, length: 30.0, depth: 0.5 };
        let w = Water::River {
            line: vec![[0.0, 50.0], [600.0, 50.0]],
            water: vec![0.0, 0.0],
            half: vec![10.0, 10.0],
            fords: vec![ford],
            cliffs: vec![],
            stretches: vec![],
        };
        let g = |_: f32, z: f32| ((z - 50.0).abs() - 11.0) * 0.5;
        let shore = place(&w, &ShoreSettings::of(0.0, 0.85).with_decals(0.85, 0.85), &ShoreKeys::default(), &g, &|_, _| false, 9);
        let (shore_d, bed_d): (Vec<_>, Vec<_>) = shore.decals.iter().partition(|d| ShoreKeys::default().shore_decals.contains(&d.key));
        assert!(shore_d.len() > 100 && bed_d.len() > 100, "{} shore decals, {} bed decals", shore_d.len(), bed_d.len());
        // The ground meets the water 11 m from the middle (past the ribbon's 10): the shore's decals there, the bed's inside it.
        let off = |d: &&Placed| (d.z - 50.0).abs() - 11.0;
        assert!(shore_d.iter().all(|d| off(d) >= d.scale * 0.5 - 0.6 && off(d) <= d.scale * 0.5 + 0.9), "from the waterline up the bank");
        // The bed's in clumps by the waterline (inside it, a clump's radius either way), or over a ford's floor (its held stretch: 285 to
        // 315, a metre or two either way by its curve, and a clump's radius).
        let on_ford_floor = |d: &&Placed| d.x > 276.0 && d.x < 324.0 && (d.z - 50.0).abs() < 11.0;
        assert!(
            bed_d
                .iter()
                .all(|d| ShoreKeys::default().bed_decals.contains(&d.key) && (on_ford_floor(d) || (off(d) <= 0.6 && off(d) >= -6.6))),
            "on the bed"
        );
        assert!(bed_d.iter().filter(|d| on_ford_floor(d)).count() >= 10, "over the ford's floor");
        // In clumps: most have another within 3 m.
        let near = bed_d.iter().filter(|d| bed_d.iter().any(|e| !std::ptr::eq(**d, *e) && (d.x - e.x).hypot(d.z - e.z) < 3.0)).count();
        assert!(near * 10 >= bed_d.len() * 8, "clumped: {near} of {}", bed_d.len());
        assert!(shore_d.iter().all(|d| !(d.x > 270.0 && d.x < 330.0)), "no rocks' decals by the ford");
        assert!(!shore.bank_pieces.is_empty() && shore.bank_pieces.len() < 40, "now and then: {}", shore.bank_pieces.len());
        let none = ShoreKeys { bank_rocks: vec![], bank_mounds: vec![], ..ShoreKeys::default() };
        assert!(
            place(&w, &ShoreSettings::of(0.0, 0.85).with_decals(0.85, 0.85), &none, &g, &|_, _| false, 9).bank_pieces.is_empty(),
            "a game without them"
        );
        let at_ford = |x: f32| x > 270.0 && x < 330.0;
        assert!(shore.bank_pieces.iter().all(|p| !at_ford(p.x)), "no rocks or mounds at the ford's banks");
        assert!(place(&w, &ShoreSettings::of(0.0, 0.0), &ShoreKeys::default(), &g, &|_, _| false, 9).decals.is_empty(), "none asked");
    }

    #[test]
    fn a_cliff_banks_pieces_line_its_side_and_nothing_else_grows_there() {
        use crate::river_bed::{CLIFF_PIECE_OUT, CliffBank};
        // Along +x at z 50, 20 m wide; a cliff on its left (+z) from 50 to 150 m along.
        let cliff = CliffBank { from: 50.0, to: 150.0, side: 1.0 };
        let w = Water::River {
            line: vec![[0.0, 50.0], [200.0, 50.0]],
            water: vec![0.0, 0.0],
            half: vec![10.0, 10.0],
            fords: vec![],
            cliffs: vec![cliff],
            stretches: vec![],
        };
        let keys = ShoreKeys { cliffs: vec!["cliff_a".into(), "cliff_b".into()], cliff_ends: vec![], ..ShoreKeys::default() };
        let g = |_: f32, z: f32| if (z - 50.0).abs() < 8.0 { -1.0 } else { 0.5 };
        let shore = place(&w, &ShoreSettings::of(0.85, 0.85), &keys, &g, &|_, _| false, 3);
        assert_eq!(shore.cliffs.len(), (100.0 / CLIFF_STEP).ceil() as usize, "{:?}", shore.cliffs);
        let out = 50.0 + 10.0 + CLIFF_PIECE_OUT as f32;
        for c in &shore.cliffs {
            let p = &c.placed;
            assert!((p.z - out).abs() < 1e-3 && p.x > 50.0 && p.x < 150.0 && p.y <= CLIFF_PIECE_LIFT + 1e-6, "{p:?}");
            // Its long side along the river, its face (-z) turned to it (to -z here: no turn).
            assert!(p.yaw.rem_euclid(360.0) < 1e-3 || (p.yaw.rem_euclid(360.0) - 360.0).abs() < 1e-3, "{p:?}");
        }

        // Whole and upright in the middle; sunk at its ends, leaning up towards the middle along the river.
        let mid = shore.cliffs.iter().find(|c| (c.placed.x - 100.0).abs() < CLIFF_STEP).expect("a middle piece");
        assert!((mid.placed.y - CLIFF_PIECE_LIFT).abs() < 1e-4 && (mid.up[1] - 1.0).abs() < 1e-6, "{mid:?}");
        let (first, last) = (&shore.cliffs[0], &shore.cliffs[shore.cliffs.len() - 1]);
        assert!(first.placed.y < CLIFF_PIECE_LIFT - 1.0 && first.up[0] < -0.05, "{first:?}");
        assert!(last.placed.y < CLIFF_PIECE_LIFT - 1.0 && last.up[0] > 0.05, "{last:?}");

        let on_bank = |p: &&Placed| p.z > 52.5 && p.x > 52.0 && p.x < 148.0;
        assert!(shore.reeds.iter().chain(&shore.stones).chain(&shore.bank_pieces).filter(on_bank).count() == 0, "nothing on its bank");
        assert!(shore.reeds.iter().chain(&shore.stones).any(|p| p.z < 50.0 && p.x > 52.0 && p.x < 148.0), "the other bank as ever");
        // The right bank: its pieces turned round.
        let right = Water::River {
            line: vec![[0.0, 50.0], [200.0, 50.0]],
            water: vec![0.0, 0.0],
            half: vec![10.0, 10.0],
            fords: vec![],
            cliffs: vec![CliffBank { side: -1.0, ..cliff }],
            stretches: vec![],
        };
        let shore = place(&right, &ShoreSettings::of(0.0, 0.0), &keys, &g, &|_, _| false, 3);
        assert!(
            shore.cliffs.iter().all(|c| (c.placed.z - (100.0 - out)).abs() < 1e-3 && (c.placed.yaw.rem_euclid(360.0) - 180.0).abs() < 1e-3)
        );
    }

    #[test]
    fn a_rivers_rapids_stand_out_of_its_water_with_a_splash_each_and_none_by_a_ford() {
        let ford = crate::river_bed::Ford { at: 300.0, length: 30.0, depth: crate::river_bed::FORD_DEPTH };
        let w = Water::River {
            line: vec![[0.0, 100.0], [600.0, 100.0]],
            water: vec![0.0, 0.0],
            half: vec![20.0, 20.0],
            fords: vec![ford],
            cliffs: vec![],
            stretches: vec![],
        };
        let keys = ShoreKeys::default();
        assert!(!keys.rapids.is_empty(), "Attila's table lists rapids");
        let g = |_: f32, z: f32| if (z - 100.0).abs() < 18.0 { -3.0 } else { 0.5 };
        let none = place(&w, &ShoreSettings::of(0.0, 0.0), &keys, &g, &|_, _| false, 5);
        assert!(none.rapids.is_empty(), "none by default");
        let shore = place(&w, &ShoreSettings::of(0.0, 0.0).with_rapids(0.85), &keys, &g, &|_, _| false, 5);
        assert!(shore.rapids.len() >= 10, "{} rock(s)", shore.rapids.len());
        assert_eq!(shore.rapid_splashes.len(), shore.rapids.len(), "a splash each");
        for r in &shore.rapids {
            let top = keys.rapids.iter().find(|k| k.key == r.key).unwrap().top;
            let out = r.y + top;
            assert!((0.5..=2.1).contains(&out), "{r:?} stands {out} m out");
            assert!((r.z - 100.0).abs() <= 20.0 - RAPID_EDGE + 1e-3, "on the water, off its edges: {r:?}");
            assert!((r.x - 300.0).abs() > 15.0 + RAPID_FORD - 8.0, "not by the ford: {r:?}");
        }

        // Some alone, some in clumps.
        let near = |a: &Placed| shore.rapids.iter().filter(|b| (a.x - b.x).hypot(a.z - b.z) < 12.0).count();
        assert!(shore.rapids.iter().any(|a| near(a) == 1) && shore.rapids.iter().any(|a| near(a) >= 3));
    }

    #[test]
    fn the_shores_buildings_have_sizes_that_go_to_1_at_the_models_size_in_the_same_places() {
        let w = Water::River {
            line: vec![[0.0, 100.0], [600.0, 100.0]],
            water: vec![0.0, 0.0],
            half: vec![20.0, 20.0],
            fords: vec![],
            cliffs: vec![],
            stretches: vec![],
        };
        let keys = ShoreKeys::default();
        let s = ShoreSettings::of(0.5, 0.85);
        let g = |_: f32, z: f32| ((z - 100.0).abs() - 20.0) * 0.3;
        let sized_layers = shore_layers(&keys, &s);
        let lay = |layers: &[Layer]| {
            let lk = layers.iter().map(|l| Keys::of_props(&l.keys, &[])).collect::<Vec<_>>();
            place_layers(&w, &s, &keys, &FeatureSizes::default(), layers, &lk, &g, &|_, _| false, 3)
        };
        let sized = lay(&sized_layers);
        let mut plain_layers = sized_layers.clone();
        at_model_size(&mut plain_layers);
        let plain = lay(&plain_layers);
        assert_eq!(plain, place(&w, &s, &keys, &g, &|_, _| false, 3), "the vanilla shore");

        let buildings = |sh: &Shore| sh.stones.iter().chain(&sh.bank_pieces).cloned().collect::<Vec<_>>();
        let (a, b) = (buildings(&plain), buildings(&sized));
        assert!(!a.is_empty() && a.iter().all(|p| p.scale == 1.0));
        assert!(b.iter().filter(|p| p.scale != 1.0).count() > b.len() / 2, "most sized");
        assert!(b.iter().all(|p| (0.8..=1.4).contains(&p.scale)));
        assert_eq!(a.len(), b.len());
        assert!(
            a.iter().zip(&b).all(|(a, b)| (a.key.as_str(), a.x, a.y, a.z, a.yaw) == (b.key.as_str(), b.x, b.y, b.z, b.yaw)),
            "same places"
        );
        assert_eq!(plain.reeds, sized.reeds, "the plants as they were");
    }

    #[test]
    fn a_waters_own_buildings_take_their_sizes_in_the_same_places() {
        let ford = crate::river_bed::Ford { at: 300.0, length: 30.0, depth: crate::river_bed::FORD_DEPTH };
        let cliff = crate::river_bed::CliffBank { from: 400.0, to: 500.0, side: 1.0 };
        let w = Water::River {
            line: vec![[0.0, 100.0], [600.0, 100.0]],
            water: vec![0.0, 0.0],
            half: vec![20.0, 20.0],
            fords: vec![ford],
            cliffs: vec![cliff],
            stretches: vec![],
        };
        let keys = ShoreKeys::default();
        let g = |_: f32, z: f32| if (z - 100.0).abs() < 18.0 { -3.0 } else { 0.5 };
        let s = ShoreSettings::of(0.0, 0.0).with_rapids(0.85);
        let lay = |sizes: &FeatureSizes| place_layers(&w, &s, &keys, sizes, &[], &[], &g, &|_, _| false, 5);
        let plain = lay(&FeatureSizes::default());
        let sizes = FeatureSizes { ford_stones: (0.5, 0.7), rapids: (1.5, 2.0), falls_rocks: (1.0, 1.0), end_rocks: (2.0, 3.0) };
        let sized = lay(&sizes);
        let (stones, rapids, ends) = (&sized.stones, &sized.rapids, &sized.bank_pieces);
        assert!(!stones.is_empty() && !rapids.is_empty() && !ends.is_empty(), "ford stones, rapids and cliff end rocks");
        assert!(plain.stones.iter().chain(&plain.rapids).chain(&plain.bank_pieces).all(|p| p.scale == 1.0), "1 by default");
        let within = |list: &[Placed], (lo, hi): (f32, f32)| list.iter().all(|p| (lo..=hi).contains(&p.scale));
        assert!(within(stones, sizes.ford_stones) && within(rapids, sizes.rapids) && within(ends, sizes.end_rocks));
        for (a, b) in [(&plain.stones, stones), (&plain.rapids, rapids), (&plain.bank_pieces, ends)] {
            assert_eq!(a.len(), b.len());
            assert!(a.iter().zip(b).all(|(a, b)| (a.key.as_str(), a.x, a.z, a.yaw) == (b.key.as_str(), b.x, b.z, b.yaw)), "same places");
        }

        // A rapids' rock keeps its top where it was.
        for (a, b) in plain.rapids.iter().zip(rapids) {
            let top = keys.rapids.iter().find(|k| k.key == a.key).unwrap().top;
            assert!(((a.y + top) - (b.y + top * b.scale)).abs() < 1e-4, "{a:?} {b:?}");
        }
    }

    #[test]
    fn a_lakes_banks_take_decals_and_rocks_along_its_outline_either_way_round() {
        // A square lake 100 m a side, its water at 0; the ground meeting it at the outline, half a metre a metre, 2 m deep inside.
        let square = vec![[50.0, 50.0], [150.0, 50.0], [150.0, 150.0], [50.0, 150.0]];
        let g = |x: f32, z: f32| {
            let d = (x - 100.0).abs().max((z - 100.0).abs()) - 50.0;
            if d < -4.0 { -2.0 } else { d * 0.5 }
        };
        let keys = ShoreKeys { bank_rocks: vec!["rock_flat".into()], bank_mounds: vec!["mound".into()], ..ShoreKeys::default() };
        let s = ShoreSettings::of(0.0, 0.85).with_decals(0.85, 0.85);
        let edge = |x: f32, z: f32| (x - 100.0).abs().max((z - 100.0).abs()) - 50.0;
        let mut counts = vec![];
        for outline in [square.clone(), square.iter().rev().copied().collect::<Vec<_>>()] {
            let w = Water::Lake { outline, water: 0.0, cliffs: vec![] };
            let shore = place(&w, &s, &keys, &g, &|_, _| false, 4);
            let shore_decals = shore.decals.iter().filter(|d| keys.shore_decals.contains(&d.key)).collect::<Vec<_>>();
            let bed_decals = shore.decals.iter().filter(|d| keys.bed_decals.contains(&d.key)).collect::<Vec<_>>();
            assert!(shore_decals.len() > 40 && !bed_decals.is_empty(), "{} {}", shore_decals.len(), bed_decals.len());
            // The waterline is at the outline (the ground meets the water there): the shore decals over it, up the bank (half their
            // size, 2.5 .. 4 m, and a little more); the bed's clumps under the water.
            for d in &shore_decals {
                let e = edge(d.x, d.z);
                assert!((0.0..=4.5).contains(&e), "a shore decal by the waterline: {e} at {d:?}");
            }

            for d in &bed_decals {
                assert!(g(d.x, d.z) < 0.0, "a bed decal under the water: {d:?}");
            }

            assert!(shore.bank_pieces.iter().all(|p| edge(p.x, p.z) > 1.5), "rocks and mounds on the bank");
            counts.push((shore_decals.len(), bed_decals.len()));
        }

        // Either way round: the same banks.
        assert!(counts[0].0.abs_diff(counts[1].0) < counts[0].0 / 5, "{counts:?}");
    }

    #[test]
    fn a_lakes_cliff_bank_lines_its_stretch_and_all_round_lines_all_of_it() {
        use crate::river_bed::{CLIFF_PIECE_OUT, LakeCliff, lake_walk, walk_place};
        // A square lake 100 m a side (counter-clockwise: walked the other way), its water at 0, the ground 2 m under it, 0.5 over.
        let square = vec![[50.0, 50.0], [150.0, 50.0], [150.0, 150.0], [50.0, 150.0]];
        let g = |x: f32, z: f32| if (x - 100.0).abs().max((z - 100.0).abs()) < 49.0 { -2.0 } else { 0.5 };
        let keys = ShoreKeys { cliffs: vec!["cliff_a".into()], cliff_ends: vec!["end_a".into()], ..ShoreKeys::default() };
        let walk = lake_walk(&square.iter().map(|p| [f64::from(p[0]), f64::from(p[1])]).collect::<Vec<_>>());
        // The stretch of the side at z 50 (x 60 .. 140), wherever the walk has it.
        let (a, _) = walk_place(&walk, 60.0, 50.0);
        let (b, _) = walk_place(&walk, 140.0, 50.0);
        let cliff = LakeCliff { from: a.min(b), to: a.max(b), whole: false };
        let w = Water::Lake { outline: square.clone(), water: 0.0, cliffs: vec![cliff] };
        let shore = place(&w, &ShoreSettings::of(0.85, 0.85), &keys, &g, &|_, _| false, 3);
        assert!(shore.cliffs.len() >= 6, "{}", shore.cliffs.len());
        for c in &shore.cliffs {
            let p = &c.placed;
            assert!(p.x > 55.0 && p.x < 145.0, "along its stretch: {p:?}");
            assert!((p.z - (50.0 - CLIFF_PIECE_OUT as f32)).abs() < 0.5, "a few metres into the water: {p:?}");
            // Its face (-z) to the water (+z here): turned half round.
            assert!((p.yaw.rem_euclid(360.0) - 180.0).abs() < 1.0, "facing the water: {p:?}");
        }

        assert!(shore.bank_pieces.iter().any(|p| p.key == "end_a"), "rocks at its ends");
        let reeds_there = shore.reeds.iter().filter(|r| r.x > 70.0 && r.x < 130.0 && r.z < 60.0).count();
        assert_eq!(reeds_there, 0, "nothing of the shore's at its face");
        assert!(shore.reeds.iter().any(|r| r.z > 140.0), "the other banks keep theirs");

        let all = Water::Lake { outline: square, water: 0.0, cliffs: vec![LakeCliff::WHOLE] };
        let shore = place(&all, &ShoreSettings::of(0.85, 0.85), &keys, &g, &|_, _| false, 3);
        let sides = [
            shore.cliffs.iter().any(|c| c.placed.z < 60.0),
            shore.cliffs.iter().any(|c| c.placed.z > 140.0),
            shore.cliffs.iter().any(|c| c.placed.x < 60.0),
            shore.cliffs.iter().any(|c| c.placed.x > 140.0),
        ];
        assert!(sides.iter().all(|&s| s), "all round: {sides:?}");
        assert!(shore.cliffs.iter().all(|c| c.up[1] > 0.999), "upright: no ends to lean down to");
        assert!(!shore.bank_pieces.iter().any(|p| p.key == "end_a"), "no ends");
        assert!(shore.reeds.is_empty(), "no shore under its faces: {}", shore.reeds.len());
    }

    #[test]
    fn a_stretch_of_its_own_changes_the_shore_there_only() {
        // Thick reeds along the river but none from 80 to 160 m along.
        let none = ShoreSettings::of(0.0, 0.25);
        let w = Water::River {
            line: vec![[0.0, 50.0], [240.0, 50.0]],
            water: vec![0.0, 0.0],
            half: vec![10.0, 10.0],
            fords: vec![],
            cliffs: vec![],
            stretches: vec![ShoreStretch { from: 80.0, to: 160.0, settings: none }],
        };
        let base = ShoreSettings::of(0.85, 0.25);
        assert_eq!(w.settings_at(120.0, &base).reeds, 0.0);
        assert_eq!(w.settings_at(20.0, &base).reeds, 0.85);
        assert!((w.settings_at(80.0, &base).reeds - 0.425).abs() < 1e-6, "halfway at its end");
        let g = |_: f32, z: f32| if (z - 50.0).abs() < 9.0 { -1.0 } else { 0.5 };
        let shore = place(&w, &base, &ShoreKeys::default(), &g, &|_, _| false, 3);
        let reeds = |a: f32, b: f32| shore.reeds.iter().filter(|p| p.x > a && p.x < b).count();
        assert_eq!(reeds(90.0, 150.0), 0, "none in its stretch");
        assert!(reeds(10.0, 70.0) > 20 && reeds(170.0, 230.0) > 20, "thick either side: {} {}", reeds(10.0, 70.0), reeds(170.0, 230.0));
    }

    #[test]
    fn a_cliff_bank_has_rocks_at_its_ends_and_no_pieces_where_its_bank_folds() {
        use crate::river_bed::{CLIFF_PIECE_OUT, CliffBank};
        // Its ends' rocks: two by each end on its side, none at the river's own end.
        let line = vec![[0.0, 50.0], [200.0, 50.0]];
        let (water, half) = (vec![0.0, 0.0], vec![10.0, 10.0]);
        let keys = vec!["rock".to_owned()];
        let rocks =
            cliff_end_rocks(&line, &water, &half, &CliffBank { from: 50.0, to: 150.0, side: 1.0 }, &keys, (1.0, 1.0), &|_, _| 2.0, 1);
        assert_eq!(rocks.len(), 4, "{rocks:?}");
        // Off its pieces' line (z 57) where their face is half its height (half its ramp, 24 m, in): one at their foot, one on the bank on.
        let near = |x: f32, z: f32| rocks.iter().any(|p| (p.x - x).abs() < 1e-3 && (p.z - z).abs() < 1e-3);
        assert!(near(62.0, 54.0) && near(56.0, 60.0) && near(138.0, 54.0) && near(144.0, 60.0), "{rocks:?}");
        assert!(rocks.iter().all(|p| p.y < 2.0), "sunk into the ground: {rocks:?}");
        let deep =
            cliff_end_rocks(&line, &water, &half, &CliffBank { from: 50.0, to: 150.0, side: 1.0 }, &keys, (1.0, 1.0), &|_, _| -5.0, 1);
        assert!(deep.is_empty(), "none in open water: {deep:?}");
        let to_end =
            cliff_end_rocks(&line, &water, &half, &CliffBank { from: 50.0, to: 200.0, side: 1.0 }, &keys, (1.0, 1.0), &|_, _| 2.0, 1);
        assert_eq!(to_end.len(), 2, "{to_end:?}");

        // A tight bend (a right angle) with its cliff on the inside: no piece nearer the river than its offset.
        let line = vec![[0.0, 0.0], [100.0, 0.0], [100.0, -100.0]];
        let c = CliffBank { from: 40.0, to: 160.0, side: -1.0 };
        let pieces = cliff_pieces(&line, &[0.0; 3], &[20.0; 3], &c, &keys, 1);
        let off = 20.0 + CLIFF_PIECE_OUT as f32;
        assert!(!pieces.is_empty());
        for p in &pieces {
            let d = line.windows(2).map(|w| segment_distance([p.placed.x, p.placed.z], w[0], w[1])).fold(f32::INFINITY, f32::min);
            assert!(d > off - 1.0, "{p:?} is {d} m from the river");
        }
    }

    #[test]
    fn reeds_grow_in_beds_with_gaps_between() {
        let (w, g) = river();
        let shore = place(&w, &ShoreSettings::of(0.5, 0.0), &ShoreKeys::default(), &g, &|_, _| false, 11);
        // Along the river in 4 m stretches: some full, some empty.
        let mut bins = [0usize; 50];
        for r in shore.reeds.iter().filter(|r| r.z > 50.0) {
            bins[((r.x / 4.0) as usize).min(49)] += 1;
        }

        let empty = bins.iter().filter(|&&n| n == 0).count();
        let full = bins.iter().filter(|&&n| n >= 8).count();
        assert!(empty >= 8 && full >= 8, "beds and gaps: {bins:?}");
    }

    #[test]
    fn a_bridge_over_the_river_clears_its_shore_under_it_and_nowhere_else() {
        let (w, g) = river();
        let s = ShoreSettings::of(1.0, 1.0).with_decals(1.0, 1.0);
        let full = place(&w, &s, &ShoreKeys::default(), &g, &|_, _| false, 5);
        // A kit bridge across the river at x 100 (8 m wide, 30 m long, turned), and a road's deck across it at x 160 (6 m wide).
        let quad = Cover::Quad([[96.0, 35.0], [104.0, 35.0], [104.0, 65.0], [96.0, 65.0]]);
        let band = Cover::Band { line: vec![[160.0, 30.0], [160.0, 70.0]], half: 3.0 };
        let mut cleared = full.clone();
        cleared.clear_under(&[quad.clone(), band.clone()], BRIDGE_MARGIN);
        let under = |p: &Placed| (p.x - 100.0).abs() <= 4.0 + BRIDGE_MARGIN || (p.x - 160.0).abs() <= 3.0 + BRIDGE_MARGIN;
        let solid = |sh: &Shore| sh.reeds.iter().chain(&sh.stones).chain(&sh.bank_pieces).cloned().collect::<Vec<_>>();
        assert!(solid(&full).iter().any(under), "the test river has a shore under both bridges");
        assert!(!solid(&cleared).iter().any(under), "none left under either");
        let kept = solid(&full).into_iter().filter(|p| !under(p)).collect::<Vec<_>>();
        assert_eq!(kept, solid(&cleared), "everything else as it was");
        assert_eq!(full.decals, cleared.decals, "decals stay");
        assert_eq!(full.splashes, cleared.splashes, "splashes stay");
    }

    #[test]
    fn a_cover_takes_its_margin_and_either_winding() {
        let q = Cover::Quad([[0.0, 0.0], [0.0, 10.0], [4.0, 10.0], [4.0, 0.0]]);
        assert!(q.covers(2.0, 5.0, 0.0) && q.covers(5.5, 5.0, 2.0) && !q.covers(6.5, 5.0, 2.0));
        let b = Cover::Band { line: vec![[0.0, 0.0], [10.0, 0.0]], half: 1.0 };
        assert!(b.covers(5.0, 2.5, 2.0) && !b.covers(5.0, 3.5, 2.0) && b.covers(11.5, 0.0, 1.0) && !b.covers(12.5, 0.0, 1.0));
    }

    #[test]
    fn a_shore_keeps_its_places_and_its_blocked_ground() {
        let (w, g) = river();
        let s = ShoreSettings::default();
        let a = place(&w, &s, &ShoreKeys::default(), &g, &|_, _| false, 3);
        assert_eq!(a, place(&w, &s, &ShoreKeys::default(), &g, &|_, _| false, 3), "the same each time");
        assert_ne!(a, place(&w, &s, &ShoreKeys::default(), &g, &|_, _| false, 4), "another seed, another shore");
        let b = place(&w, &s, &ShoreKeys::default(), &g, &|x, _| x < 100.0, 3);
        assert!(b.reeds.iter().chain(&b.stones).all(|p| p.x >= 100.0));
        assert!(b.reeds.iter().all(|p| a.reeds.contains(p)), "what is left is where it was");
        assert!(place(&w, &ShoreSettings::of(0.0, 0.0), &ShoreKeys::default(), &g, &|_, _| false, 3) == Shore::default(), "none");
    }

    #[test]
    fn a_lakes_shore_runs_round_its_outline() {
        let w = Water::Lake { outline: vec![[0.0, 0.0], [60.0, 0.0], [60.0, 60.0], [0.0, 60.0]], water: 0.0, cliffs: vec![] };
        // A bowl: 0.3 under the water a metre in from the outline, deeper further in, rising outside.
        let g = |x: f32, z: f32| {
            let e = x.min(60.0 - x).min(z).min(60.0 - z);
            if e > 0.0 { -0.3 * e } else { -0.2 * e }
        };
        let shore = place(&w, &ShoreSettings::of(0.85, 0.5), &ShoreKeys::default(), &g, &|_, _| false, 1);
        let reeds = shore.reeds.iter().filter(|r| ShoreKeys::default().reeds.contains(&r.key)).collect::<Vec<_>>();
        assert!(!reeds.is_empty());
        assert!(reeds.iter().all(|r| g(r.x, r.z) >= -0.8 - 1e-4), "in the shallows or on the bank");
        assert!(reeds.iter().all(|r| !(r.x > 4.0 && r.x < 56.0 && r.z > 4.0 && r.z < 56.0)), "none in the deep middle");
    }

    #[test]
    fn the_shores_tables_read_and_a_file_over_them_replaces_its_lists() {
        for (game, text) in BUILT_IN {
            let k = parse_with(text, &[]).unwrap_or_else(|e| panic!("{game}: {e}"));
            assert!(!k.reeds.is_empty() && !k.bed_decals.is_empty(), "{game}");
        }

        let over = |t: &str| [("shores_mine.toml".to_owned(), t.to_owned())];
        let k = parse_with(BUILT_IN[0].1, &over("mod_key = \"\"\nreeds = [\"my_reed\"]\nsplash = \"my_splash\"\n")).unwrap();
        let shipped = ShoreKeys::default();
        assert_eq!((k.reeds.as_slice(), k.splash.as_str()), (["my_reed".to_owned()].as_slice(), "my_splash"));
        assert_eq!(k.stones, shipped.stones, "the lists it does not have stay");
        assert!(parse_with(BUILT_IN[0].1, &over("mod_key = \"\"\nstones = []\n")).is_err(), "an empty list");
        assert!(parse_with(BUILT_IN[0].1, &over("mod_key = \"\"\nreeds = [\" \"]\n")).is_err(), "an empty key");
        assert!(
            parse_with(BUILT_IN[0].1, &over("mod_key = \"\"\nbank_mounds = []\n")).is_ok_and(|k| k.bank_mounds.is_empty()),
            "no mounds"
        );
    }

    #[test]
    fn the_amounts_read_by_name() {
        assert_eq!(amount("thick"), Some(0.85));
        assert_eq!(amount(" none "), Some(0.0));
        assert_eq!(amount("lots"), None);
    }

    #[test]
    fn a_coasts_presets_lay_along_its_coastline_as_the_kits_coasts_do() {
        // A beach along z = 100, the land rising a metre every ten (as the kit's coast tiles' beaches), the sea floor falling as much.
        let ground = |_x: f32, z: f32| (z - 100.0) * 0.1;
        let line = crate::coast::Coastline::trace(&ground, [0.0, 0.0, 1000.0, 200.0], 1.0, 0.0);
        let w = Water::Coast(std::sync::Arc::new(line));
        let keys = ShoreKeys::default();
        let s = ShoreSettings::default();
        let lay = |name: &str| {
            let layers = coast_layers(&keys, name);
            let lk = layers.iter().map(|l| Keys::of_list(&l.keys.keys)).collect::<Vec<_>>();
            place_layers(&w, &s, &keys, &FeatureSizes::default(), &layers, &lk, &ground, &|_, _| false, 7)
        };
        let per_100m = |n: usize| n as f32 / 10.0;

        let rocky = lay(ROCKY_COAST);
        let beach = rocky.decals.iter().filter(|d| keys.beach_decals.contains(&d.key)).collect::<Vec<_>>();
        assert!(beach.iter().all(|d| d.z >= 100.0 - 10.0 && d.z <= 100.0 - 1.0), "the beach decals under the water, 1 to 10 m out");
        assert!(beach.iter().all(|d| (d.yaw.rem_euclid(180.0) - 0.0).min(180.0 - d.yaw.rem_euclid(180.0)) <= 5.5), "along the coast");
        let rocks = rocky.stones.iter().filter(|r| keys.coast_rocks.contains(&r.key)).count();
        let small = rocky.stones.iter().filter(|r| keys.coast_stones.contains(&r.key)).count();
        let dirt = rocky.decals.iter().filter(|d| keys.coast_decals.contains(&d.key)).count();
        println!(
            "rocky per 100 m: beach {} rocks {} small {} dirt {}",
            per_100m(beach.len()),
            per_100m(rocks),
            per_100m(small),
            per_100m(dirt)
        );
        assert!((1.0..=4.0).contains(&per_100m(beach.len())), "about two beach decals a 100 m");
        // The kit's: some 20 rocks and 28 small ones a 100 m, in clusters (how much of a coast they cover goes with the seed).
        assert!((5.0..=40.0).contains(&per_100m(rocks)), "some 20 rocks a 100 m");
        assert!((8.0..=50.0).contains(&per_100m(small)), "some 28 small rocks a 100 m");
        assert!((15.0..=45.0).contains(&per_100m(dirt)), "about 30 dirt decals a 100 m");
        assert!(rocky.stones.iter().all(|r| r.z >= 100.0 - 17.5 && r.z <= 100.0 + 18.5), "within the coast's band");
        // In clusters: open beach between them (a third of the coast or more, by 25 m stretches, has no rock).
        let open = (0..40).filter(|&k| !rocky.stones.iter().any(|r| r.x >= k as f32 * 25.0 && r.x < (k + 1) as f32 * 25.0)).count();
        println!("rocky: {open} of 40 stretches of 25 m open");
        assert!(open >= 13, "open beach between the clusters: {open} of 40");

        let sandy = lay(SANDY_BEACH);
        let beach = sandy.decals.iter().filter(|d| keys.beach_decals.contains(&d.key)).count();
        println!("sandy per 100 m: beach {} stones {}", per_100m(beach), per_100m(sandy.reeds.len()));
        assert!((4.0..=8.0).contains(&per_100m(beach)), "about six beach decals a 100 m");
        assert!(sandy.stones.is_empty(), "no rocks on a landing beach");
        assert!((1.0..=10.0).contains(&per_100m(sandy.reeds.len())), "a few stones in clumps");

        let marsh = lay(MARSH_COAST);
        assert!(marsh.reeds.iter().all(|r| keys.reeds.contains(&r.key) && ground(r.x, r.z) >= -0.8), "reeds in the shallows and up");
        assert!(!marsh.reeds.is_empty() && !lay(SHINGLE_BEACH).stones.is_empty());
    }

    #[test]
    fn a_waterfalls_pieces_span_its_water() {
        let keys = ShoreKeys {
            falls: vec!["curtain".into()],
            falls_splash: vec!["splash".into()],
            falls_mist: vec!["mist".into()],
            falls_rock_splash: vec!["rock_splash".into()],
            splash: "white".into(),
            rapids: vec![RapidRock { key: "rock".into(), top: 5.0 }],
            cliff_ends: vec!["end".into()],
            ..ShoreKeys::default()
        };
        // Flowing along +x, 20 m wide, from 0 down to -4.
        let f = FallsSpot { at: [50.0, 10.0], dir: [1.0, 0.0], width: 20.0, lip: 0.0, foot: -4.0 };
        let p = falls_pieces(&f, &keys, &FeatureSizes::default(), &|_, _| -6.0, &|_, _| false, 3);
        let curtains = p.falls.iter().filter(|q| q.key == "curtain").collect::<Vec<_>>();
        // A 4 m drop: scale 2, a curtain every 2.2 m across 20 m.
        // Across 20 m, a curtain every 2.2 m (10) but where rocks break it.
        assert!((1..=10).contains(&curtains.len()), "{}", curtains.len());
        // Across 60 m, rocks break it here and there: over the lip, on it, the curtain cut either side.
        let wide = falls_pieces(&FallsSpot { width: 60.0, ..f }, &keys, &FeatureSizes::default(), &|_, _| -6.0, &|_, _| false, 3);
        let sheet = wide.falls.iter().filter(|q| q.key == "curtain").collect::<Vec<_>>();
        let breaks = wide.rapids.iter().filter(|r| r.y + 5.0 > -0.1).collect::<Vec<_>>();
        assert!(!breaks.is_empty() && sheet.len() < 28, "{} curtain(s), {} break(s)", sheet.len(), breaks.len());
        assert!(breaks.iter().all(|r| r.y + 5.0 < 2.1 && r.x < 51.0), "over the lip, on it");
        assert!(sheet.iter().all(|c| breaks.iter().all(|r| (c.z - r.z).abs() >= LIP_BREAK_GAP - 1e-3)), "the curtain cut by them");
        assert!(curtains.iter().all(|c| c.scale == 2.0), "bigger with the drop");
        assert!(curtains.iter().all(|c| c.y == 0.0 && (c.z - 10.0).abs() <= 10.0 && c.x > 50.0 && c.x < 51.0), "at the lip, across");
        // Turned so their fall (the effect's +z: the yaw takes it to (sin, cos)) runs downstream (+x).
        for c in &curtains {
            let yaw = c.yaw.to_radians();
            assert!((yaw.sin() - 1.0).abs() < 1e-4 && yaw.cos().abs() < 1e-4, "{}", c.yaw);
        }
        let splashes = p.falls.iter().filter(|q| q.key == "splash").collect::<Vec<_>>();
        assert!(splashes.len() == 7 && splashes.iter().all(|s| s.y == -4.0 && s.x > 51.0), "two rows in the pool: {}", splashes.len());
        assert!(p.falls.iter().any(|q| q.key == "mist") && p.falls.iter().any(|q| q.key == "white"), "mist and white water");
        let past = p.falls.iter().filter(|q| q.key == "white").map(|q| q.x).fold(f32::MAX, f32::min);
        assert!(splashes.iter().all(|s| s.x < past), "white water past the pool");
        let foot = p.rapids.iter().filter(|r| r.y + 5.0 <= -0.1).collect::<Vec<_>>();
        assert!(foot.iter().all(|r| r.y + 5.0 > -4.0 && r.y + 5.0 < -2.0), "rocks standing out of the pool, under the lip");
        assert_eq!(p.falls.iter().filter(|q| q.key == "rock_splash").count(), foot.len(), "a splash on each foot rock");
        assert_eq!(p.bank_pieces.len(), 4, "the lip's ends and the pool's sides");
        // Blocked everywhere: nothing.
        let none = falls_pieces(&f, &keys, &FeatureSizes::default(), &|_, _| -6.0, &|_, _| true, 3);
        assert!(none.falls.is_empty() && none.rapids.is_empty() && none.bank_pieces.is_empty());
    }
}
