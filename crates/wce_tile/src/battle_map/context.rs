//! A battle map seen from one tile: the map's placements (a kit map filled as BOB does, or the campaign's tile map as the game ships it), where a
//! tile is placed, what is around a spot, and how a placed tile's own frame maps into another one's (docs/re/battle_maps.md).
//!
//! Frames. A tile's own frame is the one it is edited in: x along its columns, z along its rows with row 0 (of the tile database's cells) at
//! the +z edge, 128 units a cell. A map cell (x, y) has y growing down the map's image. A placement at origin (ox, oy) with rotation r puts
//! the tile point (u, v) = (x / 128, h - z / 128) at map cell `(ox, oy) + rot(u, v)`, with rot the continuous form of
//! `TILE_MAP::rotate_in_tile_space`: 0x20 (h - v, u), 0x40 (w - u, h - v), 0x80 (v, w - u).
//!
//! Heights. The game draws a battle's ground at `LF(x, z) * lf_height - vertical_offset + the tile's own height` (rigidterrain vs30_geom_new:
//! `y = t_low_res_height_map * g_height_map_lf_scale + hf * g_height_map_hf_scale - g_height_map_vertical_offset`); the shipped tiles'
//! `lf_influence_map.png` are 1 everywhere, and the map's LF texture is its `lf_heights.tif` (BOB's lf_height_map.dds differs from it in 237
//! of 46.7 million pixels on the campaign map).

use std::sync::Arc;

use super::tile_db::{Tile, TileDatabase};
use super::tile_list::TileList;
use super::tile_map::TileMap;

/// Map units (and editor units) per cell.
pub const CELL: f64 = 128.0;

/// RENDER_PARAMS of the battle tile database (`lf_height`, `vertical_offset`): Attila's; Three Kingdoms' (4000, 20) are read from its
/// settings (`wce_map_view::maps::load_map`).
pub const LF_HEIGHT: f64 = 3000.0;
pub const VERTICAL_OFFSET: f64 = 20.0;

/// The metres of the sea LF's full range (`LF * SEA_LF_HEIGHT - VERTICAL_OFFSET`): Rome 2's sea tiles' (docs/re/rome2_renderer.md),
/// taken as Attila's.
pub const SEA_LF_HEIGHT: f64 = 400.0;

/// Half the side of the battle's square (metres, about the battle's centre): a prop with `clamp_to_surface` inside it takes the terrain's
/// height, outside it the LF's (Linux `BATTLE_MAP_DEFINITION::adjust_object_heights`, the constants -1024 and 1024).
pub const BATTLE_HALF_SIDE_M: f64 = 1024.0;

/// A building's `position_type` in a building list (`BATTLEFIELD_BUILDING_POSITION_TYPE`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PositionType {
    /// 0: the file's y over the terrain's height there (LF and the tile's own).
    Relative,
    /// 1: the file's y as it is.
    Absolute,
    /// 2: the file's y over the LF there; every shipped building, and all TEd writes.
    LfRelative,
}

impl PositionType {
    /// From a building list's value (`None` for an unknown one).
    pub fn from_u32(v: u32) -> Option<Self> {
        match v {
            0 => Some(Self::Relative),
            1 => Some(Self::Absolute),
            2 => Some(Self::LfRelative),
            _ => None,
        }
    }
}

/// An object of a battle map as the game lifts it once the tiles' lists are merged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapObject {
    Building(PositionType),
    FarBuilding,
    /// A prop marker (models and decals), with its `clamp_to_surface` flag (bit 2 of its flags).
    Prop {
        clamp_to_surface: bool,
    },
    ParticleEmitter,
    /// A point light, with its `lf_relative` flag (false in a version 1 or 2 marker).
    PointLight {
        lf_relative: bool,
    },
}

/// What the game adds to an object's y.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lift {
    /// The LF's height at its x, z (`TERRAIN_SETUP::get_lf_height`).
    Lf,
    /// The terrain's height at its x, z: the LF and the tile's own (`TERRAIN_SETUP::get_height`).
    Terrain,
    /// Nothing.
    None,
}

impl MapObject {
    /// What the game adds to the object's y (Linux `BATTLE_MAP_DEFINITION::adjust_object_heights`); `in_battle`: whether its x and z
    /// (metres from the battle's centre) are both within [`BATTLE_HALF_SIDE_M`].
    pub fn lift(self, in_battle: bool) -> Lift {
        match self {
            Self::Building(PositionType::LfRelative) | Self::FarBuilding | Self::ParticleEmitter => Lift::Lf,
            Self::Building(PositionType::Relative) => Lift::Terrain,
            Self::Building(PositionType::Absolute) => Lift::None,
            Self::Prop { clamp_to_surface } => {
                if clamp_to_surface && in_battle {
                    Lift::Terrain
                } else {
                    Lift::Lf
                }
            }
            Self::PointLight { lf_relative } => {
                if lf_relative {
                    Lift::Lf
                } else {
                    Lift::Terrain
                }
            }
        }
    }
}

/// Whether a point (metres from the battle's centre) is inside the battle's square, as [`MapObject::lift`] takes it.
pub fn in_battle(x: f64, z: f64) -> bool {
    (-BATTLE_HALF_SIDE_M..=BATTLE_HALF_SIDE_M).contains(&x) && (-BATTLE_HALF_SIDE_M..=BATTLE_HALF_SIDE_M).contains(&z)
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct MapPlacement {
    /// The tile's location (`terrain\tiles\battle\<set>\<size>`) and the variation's, shared by the placements of a tile (a campaign
    /// map has half a million).
    pub location: Arc<str>,
    pub variation: Arc<str>,

    /// The origin cell.
    pub x: i32,
    pub y: i32,

    /// The tile's own size in cells (before the rotation).
    pub w: i32,
    pub h: i32,
    pub rotation: u16,
    pub flipped: bool,

    /// The climate the map gives its cells (an index into [`PlacedMap::climates`]: the database's climates; 0 also when none).
    pub climate: u8,

    /// The map names the tile without a variation (Rome 2's, version 6: the game picks one): `variation` is the tile's first, and the
    /// placement is any variation's.
    pub any_variation: bool,

    /// Which of its cells are the tile's own, where it leaves some to other tiles (the database's mask: the tile's cells row by row, the
    /// first row at its +z edge); none: all of them.
    pub mask: Option<Arc<[bool]>>,
}

impl MapPlacement {
    /// The map cells it covers: x0, y0, x1, y1 (exclusive).
    pub fn rect(&self) -> [i32; 4] {
        let (w, h) = if matches!(self.rotation, 0x20 | 0x80) { (self.h, self.w) } else { (self.w, self.h) };
        [self.x, self.y, self.x + w, self.y + h]
    }

    /// Whether a map cell is its tile's own: one it covers that its mask doesn't leave out.
    pub fn has(&self, x: i32, y: i32) -> bool {
        let r = self.rect();
        if x < r[0] || x >= r[2] || y < r[1] || y >= r[3] {
            return false;
        }

        // The tile's cell there: `rotate_in_tile_space` the other way.
        let (w, h, dx, dy) = (self.w, self.h, x - self.x, y - self.y);
        let (tx, ty) = match self.rotation {
            0x20 => (dy, h - 1 - dx),
            0x40 => (w - 1 - dx, h - 1 - dy),
            0x80 => (w - 1 - dy, dx),
            _ => (dx, dy),
        };
        self.mask.as_deref().is_none_or(|m| m.get((ty * w + tx) as usize).is_none_or(|&own| own))
    }

    /// Its own frame to map cells.
    pub fn to_map(&self) -> Affine2 {
        // (x, z) -> (u, v) = (x / 128, h - z / 128).
        let uv = Affine2 { m: [[1.0 / CELL, 0.0, 0.0], [0.0, -1.0 / CELL, f64::from(self.h)]] };
        let (w, h) = (f64::from(self.w), f64::from(self.h));
        let rot = match self.rotation {
            0x20 => Affine2 { m: [[0.0, -1.0, h], [1.0, 0.0, 0.0]] },
            0x40 => Affine2 { m: [[-1.0, 0.0, w], [0.0, -1.0, h]] },
            0x80 => Affine2 { m: [[0.0, 1.0, 0.0], [-1.0, 0.0, w]] },
            _ => Affine2::IDENTITY,
        };

        let at = Affine2 { m: [[1.0, 0.0, f64::from(self.x)], [0.0, 1.0, f64::from(self.y)]] };
        at.then_after(&rot).then_after(&uv)
    }

    /// The same tile location and variation (case and separators ignored).
    pub fn is(&self, location: &str, variation: &str) -> bool {
        norm(&self.location) == norm(location) && (self.any_variation || self.variation.eq_ignore_ascii_case(variation))
    }
}

fn norm(s: &str) -> String {
    s.replace('/', "\\").trim_matches('\\').to_lowercase()
}

/// A 2D affine map: (x, y) -> (m00 x + m01 y + m02, m10 x + m11 y + m12).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine2 {
    pub m: [[f64; 3]; 2],
}

impl Affine2 {
    pub const IDENTITY: Self = Self { m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] };

    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        let m = &self.m;
        (m[0][0] * x + m[0][1] * y + m[0][2], m[1][0] * x + m[1][1] * y + m[1][2])
    }

    /// `self ∘ other`: other first.
    pub fn then_after(&self, other: &Self) -> Self {
        let (a, b) = (&self.m, &other.m);
        let mut m = [[0.0; 3]; 2];
        for (r, row) in m.iter_mut().enumerate() {
            for (c, v) in row.iter_mut().enumerate() {
                *v = a[r][0] * b[0][c] + a[r][1] * b[1][c] + if c == 2 { a[r][2] } else { 0.0 };
            }
        }

        Self { m }
    }

    pub fn inverse(&self) -> Self {
        let m = &self.m;
        let det = m[0][0] * m[1][1] - m[0][1] * m[1][0];
        let (a, b, c, d) = (m[1][1] / det, -m[0][1] / det, -m[1][0] / det, m[0][0] / det);
        Self { m: [[a, b, -(a * m[0][2] + b * m[1][2])], [c, d, -(c * m[0][2] + d * m[1][2])]] }
    }
}

/// A map's low-frequency heights, the 16-bit image (65535 = 1), row 0 at the map's top. Its samples are shared (`SampleGrid`): with the
/// map's model when the Terrain tool has one (its edits are this field's), and between the clones of a placed map.
#[derive(Clone, Debug)]
pub struct LfField {
    pub w: u32,
    pub h: u32,
    pub values: std::sync::Arc<wce_foundation::samples::SampleGrid>,
}

impl Default for LfField {
    fn default() -> Self {
        Self::new(0, 0, vec![])
    }
}

impl PartialEq for LfField {
    fn eq(&self, o: &Self) -> bool {
        self.w == o.w && self.h == o.h && (std::sync::Arc::ptr_eq(&self.values, &o.values) || *self.values.read() == *o.values.read())
    }
}

impl LfField {
    /// A field of its own samples (`w` x `h`, row by row).
    pub fn new(w: u32, h: u32, values: Vec<u16>) -> Self {
        Self { w, h, values: std::sync::Arc::new(wce_foundation::samples::SampleGrid::new(w, h, values)) }
    }

    /// A field over shared samples.
    pub fn shared(values: std::sync::Arc<wce_foundation::samples::SampleGrid>) -> Self {
        Self { w: values.width(), h: values.height(), values }
    }

    /// Bilinear at a map point in cells (`cells_w` x `cells_h` the map's size), in metres (`LF * lf_height - vertical_offset`); clamped at the
    /// edges.
    pub fn metres(&self, x: f64, y: f64, cells_w: u32, cells_h: u32) -> f64 {
        if self.w == 0 || self.h == 0 {
            return 0.0;
        }

        let px = (x * f64::from(self.w) / f64::from(cells_w)).clamp(0.0, f64::from(self.w - 1));
        let py = (y * f64::from(self.h) / f64::from(cells_h)).clamp(0.0, f64::from(self.h - 1));
        let (x0, y0) = (px.floor() as u32, py.floor() as u32);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (fx, fy) = (px - f64::from(x0), py - f64::from(y0));
        let values = self.values.read();
        let v = |x: u32, y: u32| f64::from(values[(y * self.w + x) as usize]) / 65535.0;
        let top = v(x0, y0) * (1.0 - fx) + v(x1, y0) * fx;
        let bottom = v(x0, y1) * (1.0 - fx) + v(x1, y1) * fx;
        (top * (1.0 - fy) + bottom * fy) * LF_HEIGHT - VERTICAL_OFFSET
    }
}

/// A battle map's placements.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedMap {
    pub name: String,

    /// The LF's metres: `LF * lf_height - vertical_offset` (the tile database's `RENDER_PARAMS`: a battle map's 3000 and 20, the
    /// campaign's 712 and 38.28).
    pub lf_height: f64,
    pub vertical_offset: f64,
    pub width: u32,
    pub height: u32,
    pub placements: Vec<MapPlacement>,
    pub lf: Option<LfField>,

    /// The sea tiles' LF (`lf_sea_heights.tif`): set by the Terrain tool (its sea LF brush); none, the sea tiles stand on a flat -20 m.
    pub sea_lf: Option<LfField>,

    /// Names the database doesn't know (their size is taken as 1 x 1).
    pub unknown: Vec<String>,

    /// The database's climates by index (a placement's `climate`).
    pub climates: Vec<String>,
}

impl Default for PlacedMap {
    fn default() -> Self {
        Self {
            name: String::new(),
            lf_height: LF_HEIGHT,
            vertical_offset: VERTICAL_OFFSET,
            width: 0,
            height: 0,
            placements: vec![],
            lf: None,
            sea_lf: None,
            unknown: vec![],
            climates: vec![],
        }
    }
}

/// The database's climate names by index.
fn climate_names(db: &TileDatabase) -> Vec<String> {
    db.climates.iter().map(|c| c.name.clone()).collect()
}

/// `<tile location>\<variation>` split at the last separator.
fn split_name(name: &str) -> (String, String) {
    let n = name.replace('/', "\\");
    match n.rsplit_once('\\') {
        Some((a, b)) => (a.to_owned(), b.to_owned()),
        None => (n, String::new()),
    }
}

/// A tile's size in cells and its mask ([`MapPlacement::mask`]).
#[derive(Clone)]
struct Size {
    w: i32,
    h: i32,
    mask: Option<Arc<[bool]>>,
}

impl Size {
    fn of(t: &Tile) -> Self {
        let masked = t.mask.len() == (t.width * t.height) as usize && t.mask.contains(&false);
        Self { w: t.width, h: t.height, mask: masked.then(|| t.mask.as_slice().into()) }
    }
}

/// A name split into (location, variation) and the tile's size when the database knows it.
type SplitName = (Arc<str>, Arc<str>, Option<Size>, bool);

/// Tile sizes and first variations by normalised location, and the split names already seen.
#[derive(Default)]
struct Sizes {
    by_location: std::collections::HashMap<String, Size>,

    /// By `<location>\<variation location>`: Three Kingdoms' campaign tiles of a set share the set's folder as their location and
    /// differ by their variation, sizes too (`mountains_cold` + `large_triangle`, 44 x 43).
    by_variation: std::collections::HashMap<String, Size>,
    variations: std::collections::HashMap<String, Vec<String>>,
    names: std::collections::HashMap<String, SplitName>,
}

impl Sizes {
    fn new(db: &TileDatabase) -> Self {
        Self {
            by_location: db.tiles.iter().map(|t| (norm(&t.location), Size::of(t))).collect(),
            by_variation: db
                .tiles
                .iter()
                .flat_map(|t| t.variations.iter().map(move |v| (norm(&format!(r"{}\{}", t.location, v.location)), Size::of(t))))
                .collect(),
            variations: db
                .tiles
                .iter()
                .filter(|t| !t.variations.is_empty())
                .map(|t| (norm(&t.location), t.variations.iter().map(|v| v.location.clone()).collect()))
                .collect(),
            names: Default::default(),
        }
    }
}

impl PlacedMap {
    /// A placement of `name` (a tile's location and variation, or Rome 2's tile alone). `variation`: Rome 2's variation index (its
    /// tile list's byte 12, its tile map's cell byte 12: the game clamps it to the tile's variations, fn 0x115b9940); a tile named alone
    /// without one takes its first variation.
    #[allow(clippy::too_many_arguments)]
    fn placement(
        &mut self,
        sizes: &mut Sizes,
        name: &str,
        (x, y): (i32, i32),
        flags: u16,
        flipped: bool,
        climate: u8,
        variation: Option<u8>,
    ) -> MapPlacement {
        if !sizes.names.contains_key(name) {
            // 3K's names end in a separator (`...\8x8_a\forest0\`): split at the last one before it. A name that is a tile's location
            // is that tile (no variation).
            let trimmed = name.trim_end_matches(['\\', '/']);
            let ((location, first), any) = match sizes.variations.get(&norm(name)) {
                Some(v) => ((trimmed.replace('/', "\\"), v[0].clone()), true),
                None if sizes.by_location.contains_key(&norm(name)) => ((trimmed.replace('/', "\\"), String::new()), false),
                None => (split_name(trimmed), false),
            };

            let size =
                sizes.by_variation.get(&norm(&format!(r"{location}\{first}"))).or_else(|| sizes.by_location.get(&norm(&location))).cloned();
            sizes.names.insert(name.to_owned(), (location.into(), first.into(), size, any));
        }

        let (location, mut variation_name, size, mut any_variation) = sizes.names[name].clone();
        if any_variation
            && let Some(k) = variation
            && let Some(v) = sizes.variations.get(&norm(&location))
        {
            variation_name = v[usize::from(k).min(v.len() - 1)].as_str().into();
            any_variation = false;
        }

        let variation = variation_name;
        if size.is_none() && !self.unknown.iter().any(|u| **u == *location) {
            self.unknown.push(location.to_string());
        }

        let Size { w, h, mask } = size.unwrap_or(Size { w: 1, h: 1, mask: None });
        MapPlacement { location, variation, x, y, w, h, rotation: flags & 0xf0, flipped, climate, any_variation, mask }
    }

    /// A placement's climate name (none when the map gives none the database knows).
    pub fn climate_of(&self, p: &MapPlacement) -> Option<&str> {
        self.climates.get(usize::from(p.climate)).map(String::as_str).filter(|c| !c.is_empty())
    }

    /// The render mode (a placement's flags & 0x700) of a shared-geometry tile on the geometry layer (docs/re/battle_maps.md): the
    /// textured tile over it (0x600, everything but the geometry) is drawn instead, with its own mesh. ASSUMPTION: the bits' meaning, read
    /// from how BOB sets them (0x700 a whole tile, 0x100 geometry only, 0x600 no geometry, 0x300 the sea under a coast). The game
    /// names 0x100 and 0x200 (Linux `WARSCAPE::TILE_RENDER_MODE`: `TRM_GEOMETRY` 0x100, `TRM_BLEND` 0x200, `TRM_ALL` 0x300; packed
    /// into `BATTLE_TILE_MAP::TILE_INSTANCE::m_flags` under the mask 0x700 by `BATTLE_TILE_MAP::add_tile`, beside the rotation, 4
    /// flip_flow and 0x800 force_infield); 0x400 has no name there and its use is not decompiled. The editor draws each placement
    /// whole, so a shared mesh under a textured tile would only z-fight.
    /// The textured tile's own mesh is the shared one's, as drawn: every set that shares geometry (Attila's campaign: 23 sets on
    /// `grass_01`; Thrones': 9) has flat tiles, in the packs (their `hf_height_map.data` 75 or 96 bytes, constant) and in the kit (its
    /// `final_heights.dds`); no battle database shares geometry (2026-11-04).
    pub const GEOMETRY_ONLY: u16 = 0x100;

    /// From a battle field (`terrain.tile_list`, or the fill of a kit map); not its geometry-only placements ([`Self::GEOMETRY_ONLY`]).
    pub fn from_tile_list(name: &str, list: &TileList, db: &TileDatabase, lf: Option<LfField>) -> Self {
        let mut m = Self {
            name: name.to_owned(),
            width: list.battle_size[0],
            height: list.battle_size[1],
            lf,
            climates: climate_names(db),
            ..Default::default()
        };
        let mut sizes = Sizes::new(db);
        // Three Kingdoms' lists number the climates in their own list: to the database's by name.
        let climate_ids: Vec<u8> =
            list.climates.iter().map(|c| m.climates.iter().position(|d| d.eq_ignore_ascii_case(c)).map_or(u8::MAX, |k| k as u8)).collect();
        for p in list.placements.iter().filter(|p| p.flags & 0x700 != Self::GEOMETRY_ONLY) {
            let n = list.names.get(p.name).map_or("", String::as_str);
            // Before version 11 (Rome 2) the byte is the variation; the climate is not known.
            let (climate, variation) = if list.version < 11 {
                (u8::MAX, Some(p.climate))
            } else if climate_ids.is_empty() {
                (p.climate, None)
            } else {
                (climate_ids.get(usize::from(p.climate)).copied().unwrap_or(u8::MAX), None)
            };
            let mut pl = m.placement(&mut sizes, n, (i32::from(p.x), i32::from(p.y)), p.flags, p.flags & 4 != 0, climate, variation);
            if list.rows_from_south {
                // The map's rows from the north, as its LF's: the cells the placement covers turned over (the rotation stays: the game
                // turns a tile clockwise on its north-up map, as `MapPlacement::to_map` does).
                let r = pl.rect();
                pl.y = m.height as i32 - r[3];
            }
            m.placements.push(pl);
        }

        m
    }

    /// The placements `which` of a version 11 list (their indices; not geometry-only ones) as [`Self::from_tile_list`] makes them.
    pub fn some_of(list: &TileList, db: &TileDatabase, which: impl Iterator<Item = usize>) -> Self {
        let part = TileList {
            version: list.version,
            battle_size: list.battle_size,
            names: list.names.clone(),
            placements: which.map(|i| list.placements[i].clone()).collect(),
            ..Default::default()
        };
        Self::from_tile_list("", &part, db, None)
    }

    /// The map with the placements `gone` (indices, in order) taken away and `added` put in (each with its index in the new map, in order);
    /// the rest as they are, in their order.
    pub fn changed(&self, gone: &[usize], added: impl Iterator<Item = (usize, MapPlacement)>) -> Self {
        let mut placements = Vec::with_capacity(self.placements.len() + 64);
        let mut added = added.peekable();
        let mut from = 0;
        for end in gone.iter().copied().chain([self.placements.len()]) {
            // Those kept up to the next one gone, the new ones between them.
            while from < end {
                while let Some((_, p)) = added.next_if(|(at, _)| *at == placements.len()) {
                    placements.push(p);
                }
                let room = added.peek().map_or(usize::MAX, |(at, _)| at - placements.len());
                let n = room.min(end - from);
                placements.extend_from_slice(&self.placements[from..from + n]);
                from += n;
            }
            from = end + 1;
        }
        placements.extend(added.map(|(_, p)| p));
        Self {
            name: self.name.clone(),
            lf_height: self.lf_height,
            vertical_offset: self.vertical_offset,
            width: self.width,
            height: self.height,
            placements,
            lf: self.lf.clone(),
            sea_lf: self.sea_lf.clone(),
            unknown: self.unknown.clone(),
            climates: self.climates.clone(),
        }
    }

    /// From a saved tile map (the campaign's `tile_map.tiles`): the origin cells of both layers, not the geometry-only ones
    /// ([`Self::GEOMETRY_ONLY`]) nor a version 11 map's third layer (a 3K campaign map's sea tiles under its coasts).
    pub fn from_tile_map(name: &str, map: &TileMap, db: &TileDatabase, lf: Option<LfField>) -> Self {
        let mut m =
            Self { name: name.to_owned(), width: map.width, height: map.height, lf, climates: climate_names(db), ..Default::default() };
        let mut sizes = Sizes::new(db);
        // Version 11 numbers the climates in the map's own list: to the database's by name.
        let climate_ids: Vec<u8> =
            map.climates.iter().map(|c| m.climates.iter().position(|d| d.eq_ignore_ascii_case(c)).map_or(u8::MAX, |k| k as u8)).collect();
        for layer in &map.layers {
            for c in layer.iter().filter(|c| c.index > 0 && c.flags & 0x700 != Self::GEOMETRY_ONLY) {
                let n = map.names.get(c.index as usize - 1).map_or("", String::as_str);
                let (climate, variation) = if map.version < 8 {
                    (u8::MAX, Some(c.climate))
                } else if climate_ids.is_empty() {
                    (c.climate, None)
                } else {
                    (climate_ids.get(usize::from(c.climate)).copied().unwrap_or(u8::MAX), None)
                };
                let mut pl = m.placement(
                    &mut sizes,
                    n,
                    (i32::from(c.origin[0]), i32::from(c.origin[1])),
                    c.flags,
                    c.flipped != 0,
                    climate,
                    variation,
                );
                // Version 11 (Three Kingdoms) counts the origin's row from the map's south edge, the LF image's bottom; Attila's version 9
                // from its top, as the LF (`tile_map_rows_check`: 3K's sea tiles lie on the sea's LF at 42.7 % of origins as read and
                // 99.3 % with the rows turned, its river tiles on the river bed at 7.9 % and 95.7 %; Attila's sea at 93.4 % as read).
                if map.version == 11 {
                    let r = pl.rect();
                    pl.y = map.height as i32 - pl.y - (r[3] - r[1]);
                }

                m.placements.push(pl);
            }
        }

        m
    }

    /// The placements of a tile variation.
    pub fn find(&self, location: &str, variation: &str) -> Vec<usize> {
        (0..self.placements.len()).filter(|&i| self.placements[i].is(location, variation)).collect()
    }

    /// The placements of a tile with any variation.
    pub fn find_tile(&self, location: &str) -> Vec<usize> {
        (0..self.placements.len()).filter(|&i| norm(&self.placements[i].location) == norm(location)).collect()
    }

    /// The placements that overlap the cells `[x0, x1) x [y0, y1)`.
    pub fn in_rect(&self, r: [i32; 4]) -> Vec<usize> {
        (0..self.placements.len())
            .filter(|&i| {
                let p = self.placements[i].rect();
                p[0] < r[2] && r[0] < p[2] && p[1] < r[3] && r[1] < p[3]
            })
            .collect()
    }

    /// The LF height in metres at a map point in cells (0 without a field).
    pub fn lf_metres(&self, x: f64, y: f64) -> f64 {
        self.lf.as_ref().map_or(0.0, |f| {
            (f.metres(x, y, self.width, self.height) + VERTICAL_OFFSET) / LF_HEIGHT * self.lf_height - self.vertical_offset
        })
    }

    /// The median and range (max - min) of the LF over a cell rectangle, sampled every quarter cell. The median: the campaign LF is flat
    /// under a battle's tile (Rome 2's Carthage: 0.142 m, the battle's LF window the same), but for its edges and corners, which pulled
    /// the mean 0.2 m up.
    pub fn lf_stats(&self, r: [i32; 4]) -> (f64, f64) {
        let steps_x = ((r[2] - r[0]) * 4).max(1);
        let steps_y = ((r[3] - r[1]) * 4).max(1);
        let mut v: Vec<f64> = (0..=steps_y)
            .flat_map(|j| (0..=steps_x).map(move |i| (i, j)))
            .map(|(i, j)| self.lf_metres(f64::from(r[0]) + f64::from(i) / 4.0, f64::from(r[1]) + f64::from(j) / 4.0))
            .collect();
        v.sort_by(f64::total_cmp);
        (v[v.len() / 2], v[v.len() - 1] - v[0])
    }
}

/// Where the open tile sits in a map: its origin cell and rotation (a placement of the map, or one the user chose).
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub x: i32,
    pub y: i32,
    pub rotation: u16,
}

/// What surrounds the open tile at a spot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Context {
    /// (placement index, its own frame -> the open tile's frame), the open tile's own placement excluded.
    pub neighbours: Vec<(usize, Affine2)>,

    /// The open tile's frame -> map cells.
    pub to_map: Option<Affine2>,

    /// The cells around the open tile within the radius (the neighbours overlap it and may stick out of it).
    pub window: [i32; 4],

    /// The open tile's cells.
    pub open: [i32; 4],

    /// The median and range of the LF under the open tile (metres).
    pub lf_level: f64,
    pub lf_range: f64,
}

impl PlacedMap {
    /// The tiles within `radius` cells of the open tile (`w` x `h` cells) placed at the spot: every placement that overlaps the window and not
    /// the open tile's own cells.
    pub fn context(&self, spot: &Spot, w: i32, h: i32, radius: i32) -> Context {
        let me = MapPlacement {
            location: Arc::default(),
            variation: Arc::default(),
            x: spot.x,
            y: spot.y,
            w,
            h,
            rotation: spot.rotation,
            flipped: false,
            climate: 0,
            any_variation: false,
            mask: None,
        };
        let r = me.rect();
        let window = [
            (r[0] - radius).max(0),
            (r[1] - radius).max(0),
            (r[2] + radius).min(self.width as i32),
            (r[3] + radius).min(self.height as i32),
        ];

        let inside = self.in_rect(window);
        let to_map = me.to_map();
        let from_map = to_map.inverse();
        let neighbours = inside
            .into_iter()
            .filter(|&i| {
                let p = self.placements[i].rect();
                !(p[0] < r[2] && r[0] < p[2] && p[1] < r[3] && r[1] < p[3])
            })
            .map(|i| (i, from_map.then_after(&self.placements[i].to_map())))
            .collect();

        let (lf_level, lf_range) = self.lf_stats(r);
        Context { neighbours, to_map: Some(to_map), window, open: r, lf_level, lf_range }
    }
}

impl Context {
    /// The cells of `area` that neither a neighbour nor one of the `covered` rectangles (the open tile's, ...) covers, as rectangles (x0, y0, x1,
    /// y1 exclusive): rows of uncovered cells cut into runs, a run grown down while the rows below have the same run free.
    pub fn uncovered(&self, map: &PlacedMap, covered: &[[i32; 4]], area: [i32; 4]) -> Vec<[i32; 4]> {
        let (w, h) = ((area[2] - area[0]).max(0) as usize, (area[3] - area[1]).max(0) as usize);
        let mut taken = vec![false; w * h];
        let mut mark = |r: [i32; 4]| {
            for y in r[1].max(area[1])..r[3].min(area[3]) {
                for x in r[0].max(area[0])..r[2].min(area[2]) {
                    taken[(y - area[1]) as usize * w + (x - area[0]) as usize] = true;
                }
            }
        };

        for &r in covered {
            mark(r);
        }

        for (i, _) in &self.neighbours {
            mark(map.placements[*i].rect());
        }

        let mut out = vec![];
        for y in 0..h {
            let mut x = 0;
            while x < w {
                if taken[y * w + x] {
                    x += 1;
                    continue;
                }

                let x0 = x;
                while x < w && !taken[y * w + x] {
                    x += 1;
                }

                // Down while the same run is free.
                let mut y1 = y + 1;
                while y1 < h && (x0..x).all(|k| !taken[y1 * w + k]) {
                    y1 += 1;
                }

                for yy in y..y1 {
                    for k in x0..x {
                        taken[yy * w + k] = true;
                    }
                }

                out.push([area[0] + x0 as i32, area[1] + y as i32, area[0] + x as i32, area[1] + y1 as i32]);
            }
        }

        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placed(x: i32, y: i32, w: i32, h: i32, rotation: u16) -> MapPlacement {
        MapPlacement {
            location: Arc::default(),
            variation: Arc::default(),
            x,
            y,
            w,
            h,
            rotation,
            flipped: false,
            climate: 0,
            any_variation: false,
            mask: None,
        }
    }

    #[test]
    fn a_masked_tiles_own_cells_turn_with_it() {
        // 3 x 2 cells without the last of the first row: north-east, turned by 90 degrees south-east, by 180 south-west, by 270 north-west.
        let mask = [true, true, false, true, true, true];
        for (rotation, left_out) in [(0x10, (12, 20)), (0x20, (11, 22)), (0x40, (10, 21)), (0x80, (10, 20))] {
            let whole = placed(10, 20, 3, 2, rotation);
            let p = MapPlacement { mask: Some(mask.as_slice().into()), ..whole.clone() };
            let cells =
                |p: &MapPlacement| (0..40).flat_map(|y| (0..40).map(move |x| (x, y))).filter(|&(x, y)| p.has(x, y)).collect::<Vec<_>>();
            let r = p.rect();
            let all = (r[1]..r[3]).flat_map(|y| (r[0]..r[2]).map(move |x| (x, y))).collect::<Vec<_>>();
            assert_eq!(cells(&whole), all, "rotation {rotation:#x}");
            assert_eq!(cells(&p), all.into_iter().filter(|c| *c != left_out).collect::<Vec<_>>(), "rotation {rotation:#x}");
            for (k, own) in (0..).zip(mask) {
                let (dx, dy) = crate::battle_map::fill::rotate_in_tile_space(3, 2, rotation, k % 3, k / 3);
                assert_eq!(p.has(10 + dx, 20 + dy), own, "rotation {rotation:#x}, cell {k}");
            }
        }
    }

    #[test]
    fn rotations_follow_rotate_in_tile_space() {
        // The centre of tile cell (sx, sy) (row 0 at +z) lands in the map cell rotate_in_tile_space gives.
        for rotation in [0x10, 0x20, 0x40, 0x80] {
            let (w, h) = (3, 2);
            let p = placed(10, 20, w, h, rotation);
            for sy in 0..h {
                for sx in 0..w {
                    let (x, z) = ((f64::from(sx) + 0.5) * CELL, (f64::from(h - sy) - 0.5) * CELL);
                    let (mx, my) = p.to_map().apply(x, z);
                    let (dx, dy) = crate::battle_map::fill::rotate_in_tile_space(w, h, rotation, sx, sy);
                    assert_eq!((mx.floor() as i32, my.floor() as i32), (10 + dx, 20 + dy), "rotation {rotation:#x} cell ({sx}, {sy})");
                }
            }
        }
    }

    #[test]
    fn a_neighbour_east_is_one_tile_along_x() {
        let mut m = PlacedMap { width: 64, height: 64, ..Default::default() };
        m.placements.push(placed(10, 10, 2, 2, 0x10));
        m.placements.push(placed(12, 10, 2, 2, 0x10));
        m.placements.push(placed(10, 8, 2, 2, 0x10));
        let c = m.context(&Spot { x: 10, y: 10, rotation: 0x10 }, 2, 2, 4);
        assert_eq!(c.neighbours.len(), 2);
        // Everything of a 4-cell ring but the three tiles is uncovered, and the rectangles don't overlap them.
        let free = c.uncovered(&m, &[c.open], [6, 6, 18, 18]);
        let cells: i32 = free.iter().map(|r| (r[2] - r[0]) * (r[3] - r[1])).sum();
        assert_eq!(cells, 144 - 12);
        let east = c.neighbours.iter().find(|n| n.0 == 1).unwrap().1;
        assert_eq!(east.apply(0.0, 0.0), (256.0, 0.0));

        // North on the map (smaller y) is +z.
        let north = c.neighbours.iter().find(|n| n.0 == 2).unwrap().1;
        assert_eq!(north.apply(0.0, 0.0), (0.0, 256.0));
    }

    #[test]
    fn the_open_tile_rotated_keeps_its_own_frame() {
        let mut m = PlacedMap { width: 64, height: 64, ..Default::default() };
        m.placements.push(placed(12, 10, 1, 1, 0x10));
        // Open tile rotated by 0x20 at (10, 10), 2 x 2: the east neighbour's origin in the open frame.
        let c = m.context(&Spot { x: 10, y: 10, rotation: 0x20 }, 2, 2, 4);
        let a = c.neighbours[0].1;
        // The neighbour cell's corners map onto a 128 x 128 square of the open frame.
        let (p0, p1) = (a.apply(0.0, 0.0), a.apply(128.0, 128.0));
        assert!(((p0.0 - p1.0).abs() - 128.0).abs() < 1e-9 && ((p0.1 - p1.1).abs() - 128.0).abs() < 1e-9);
    }

    #[test]
    fn objects_are_lifted_as_the_game_adjusts_their_heights() {
        let b = |v| MapObject::Building(PositionType::from_u32(v).unwrap());
        assert_eq!((b(0).lift(true), b(1).lift(true), b(2).lift(true)), (Lift::Terrain, Lift::None, Lift::Lf));
        assert!(PositionType::from_u32(3).is_none());
        assert_eq!(MapObject::FarBuilding.lift(true), Lift::Lf);
        assert_eq!(MapObject::ParticleEmitter.lift(true), Lift::Lf);
        // A clamped prop takes the terrain inside the battle's square only.
        let clamped = MapObject::Prop { clamp_to_surface: true };
        assert_eq!((clamped.lift(in_battle(1024.0, -10.0)), clamped.lift(in_battle(1025.0, 0.0))), (Lift::Terrain, Lift::Lf));
        assert_eq!(MapObject::Prop { clamp_to_surface: false }.lift(true), Lift::Lf);
        assert_eq!(MapObject::PointLight { lf_relative: false }.lift(false), Lift::Terrain);
        assert_eq!(MapObject::PointLight { lf_relative: true }.lift(true), Lift::Lf);
    }

    /// Two tiles of one location, told apart by their variations, and one without variations.
    fn three_kingdoms_tiles() -> TileDatabase {
        use super::super::tile_db::{Climate, Tile, Variation};
        let colour = [0.0; 3];
        let tile = |location: &str, variation: Option<&str>, width, height| Tile {
            location: location.to_owned(),
            set: None,
            width,
            height,
            colour,
            mask: vec![],
            random_rotatable: false,
            encampable: false,
            variations: variation.map(|v| Variation { location: v.to_owned(), colour, barbarian: false }).into_iter().collect(),
            links: vec![],
            link_targets: vec![],
            id: 0,
        };
        TileDatabase {
            climates: ["cold", "tropical"].map(|name| Climate { name: name.to_owned(), colour }).to_vec(),
            tiles: vec![
                Tile { mask: vec![true, true, false, true, true, true], ..tile(r"battle\set", Some("3x2"), 3, 2) },
                tile(r"battle\set", Some("5x5"), 5, 5),
                tile(r"battle\sea\8x8", None, 8, 8),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn three_kingdoms_maps_count_their_rows_from_the_south_and_have_their_own_climates() {
        use super::super::tile_list::{TileList, TileListPlacement};
        use super::super::tile_map::TileMapCell;
        let db = three_kingdoms_tiles();
        let names = [r"battle\set\3x2\", r"battle\sea\8x8\"].map(str::to_owned).to_vec();
        let climates = ["tropical", "cold"].map(str::to_owned).to_vec();
        // The first tile in row 1, as it is and turned by 90 degrees, and the second in row 2.
        let placed = [(0, [0, 1], 0x710), (0, [4, 1], 0x720), (1, [0, 2], 0x710)];
        let list = |rows_from_south| TileList {
            version: 11,
            battle_size: [8, 10],
            names: names.clone(),
            climates: climates.clone(),
            placements: placed.map(|(name, [x, y], flags)| TileListPlacement { name, x, y, flags, ..Default::default() }).to_vec(),
            rows_from_south,
            ..Default::default()
        };
        let cells = placed.map(|(name, at, flags)| TileMapCell {
            index: name as i32 + 1,
            origin: at.map(|v| v as u16),
            flags,
            ..Default::default()
        });
        let map = TileMap {
            version: 11,
            width: 8,
            height: 10,
            layers: [cells.to_vec(), vec![]],
            extra_layers: vec![vec![cells[2]]],
            names: names.clone(),
            climates: climates.clone(),
            ..Default::default()
        };

        for m in [PlacedMap::from_tile_list("t", &list(true), &db, None), PlacedMap::from_tile_map("t", &map, &db, None)] {
            // Their northernmost rows: 10 rows less the row and what the tile covers (2, turned 3, and 8).
            assert_eq!(m.placements.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>(), [(0, 7), (4, 6), (0, 0)]);
            let tiles: Vec<_> = m.placements.iter().map(|p| (p.location.as_ref(), p.variation.as_ref(), p.w, p.h)).collect();
            assert_eq!(tiles, [(r"battle\set", "3x2", 3, 2), (r"battle\set", "3x2", 3, 2), (r"battle\sea\8x8", "", 8, 8)]);
            assert!(m.placements.iter().all(|p| m.climate_of(p) == Some("tropical")), "by its name, not by its number");
            assert_eq!(m.placements.iter().map(|p| p.mask.is_some()).collect::<Vec<_>>(), [true, true, false]);
        }

        let m = PlacedMap::from_tile_list("t", &list(false), &db, None);
        assert_eq!(m.placements.iter().map(|p| p.y).collect::<Vec<_>>(), [1, 1, 2]);
    }
}
