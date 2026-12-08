//! A campaign's roads and farmland as the game shows them at its start (docs/re/terry.md, "Roads", "Farmland"): the kit's map paints
//! every road `roads_climate` (level 0: `tile_map.png`'s roads are all that set's colour on `main_attila_map`), and the game upgrades a
//! road's tiles by the road's level and a farmed cell's tile by its area's group.
//!
//! - Roads: the map's `pathfinding.ppd` roads ([`super::pathfinding`]), each with region pairs and hex edges. A region's road value is
//!   the `BASIC_ROADS` bonus of its buildings in the startpos (`REGION_SLOT`s' `BUILDING_BASE`, as [`super::cities`] reads them): the
//!   sum of their road effect's `building_effects_junction` values (`att_effect_building_road`, scope `region_to_region_own`; no
//!   technology or effect bundle gives it). A road's value is the highest over its pairs of the two regions' values times 0.5, its level
//!   the 0-based index of the last of the campaign's `campaign_map_roads` thresholds it reaches, the thresholds sorted and equal ones
//!   merged (`CAMPAIGN_PATHFINDER::CAMPAIGN_PATHFINDER`, `ROAD::update_for_startpos`; Attila's main campaign `att_road_lv_1` 0 is level
//!   0, `roads_climate` staying, `lv_2` 10 level 1, `roads`, `lv_3` 40 level 2, `roads_stone`). A new campaign sets every road's level
//!   at once (`CAMPAIGN_PATHFINDER::update_for_startpos`, no turns).
//! - Its tiles: the roads in the ppd's order, level-0 roads skipped, each road's edges in order (`update_road_levels`,
//!   `ROAD::update_road_level`); a hex cell whose level changes from a to b applies `tile_upgrades.xml`'s `road<a>_to_road<b>` at its
//!   centre, to the tiles there whose current tile the group lists (`CAMPAIGN_TERRAIN_DISPLAY::update_road_level`,
//!   `TERRAIN_SCENE_NODE::upgrade_tile`): a tile takes the level of the first of its cells the game updates, and a cell on two roads
//!   the later road's (`road1_to_road2` on a tile already `roads`).
//! - A map without a `pathfinding.ppd` (none read): the editor's older rule, per region: the thresholds its value reaches (1-based), at
//!   most [`START_LEVEL`], the tiles by the highest level of the road cells whose centres lie in them, `road0_to_road<n>`.
//! - Where a road runs on the map: `map_data.esf`'s `HEX_MAP_DATA` (1016 x 720 on `main_attila_map`), 7 bytes a hex cell, row 0 the
//!   south edge: bytes 0 and 1 a u16 whose bits 0 to 8 are the region (an index into `REGIONS_BLOCK`; 171 there
//!   `att_reg_terra_incognita`, the sea and what is off the map) and bits 9 to 15 its area (`HEX_MAP_DATA::load`), byte 2 the ground
//!   type, 3 the climate type, 4 the attrition, byte 5 the cell's road edges (a 6-bit mask: 9, 18, 36 straight through, 5, 10, 20, 40,
//!   17, 34 bends), byte 6 its river's.
//!
//! The farmland: the map's `dynamic_resources.esf` (`CAMPAIGN_DYNAMIC_RESOURCES`) lists per region (its key 0xfe00 + the region's
//! index) areas with a building superchain, a level, an upgrade group (`att_sch_agriculture`, 1 to 3, `farmland_mediterranean` or
//! `farmland_northern` on `main_attila_map`) and lists of hex cells (row 0 the south edge). A new campaign farms a few cells of one list
//! per area its buildings reach, drawn from the campaign's shared random state ([`seed_farmland`]); the view draws one possible start,
//! the draws of a fixed seed ([`FARM_SEED`]).

use std::collections::HashMap;
use std::io::Cursor;

use rpfm_lib::files::Decodeable;
use rpfm_lib::files::esf::{ESF, NodeType};
use rpfm_lib::schema::Schema;
use wce_tile::battle_map::context::PlacedMap;

use super::cities::{CELL_RAW_HEIGHT, CELL_RAW_WIDTH, as_record, child, leaf, str_of, table_rows, u32_of};
use super::pathfinding::Pathfinding;

/// The road level the older per-region rule draws every road at, at most (a map without a `pathfinding.ppd`).
pub const START_LEVEL: usize = 1;

/// `NUM_EXPLORATION_POINTS_ON_AREA_CREATION_MIN` / `_MAX` (Attila's defaults).
const FARM_EXPLORE: (u32, u32) = (4, 8);

/// `CHANCE_TO_DEVELOP_NEW_HEX`, `CHANCE_TO_OPEN_EXPLORATION_POINT`, `HEX_DEVELOPED_HEX_DEVELOPMENT_CHANCE_REDUCTION`,
/// `HEX_DEVELOPED_EXPLORATION_POINT_CHANCE_INCREASE` (Attila's defaults).
const FARM_CHANCES: [u32; 4] = [100, 10, 5, 5];

/// The road set the kit's maps paint (level 0).
const BASE_SET: &str = "terrain\\tiles\\campaign\\roads_climate\\";

/// Bytes a hex cell in `HEX_MAP_DATA`.
const CELL_BYTES: usize = 7;

fn norm(s: &str) -> String {
    s.replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// A map cell (column, row; row 0 the north edge).
pub type MapCell = (i32, i32);

/// The db's road rules of a campaign.
#[derive(Clone, Debug, Default)]
pub struct RoadTables {
    /// The levels' thresholds, ascending (level 0 the first).
    pub thresholds: Vec<f64>,

    /// A building's road value.
    pub values: HashMap<String, f64>,

    /// A building's superchain and its level in its chain (`building_levels`, `building_chains`).
    pub chain_levels: HashMap<String, (String, u32)>,
}

impl RoadTables {
    /// From the db (`list` the paths under a prefix, `read` a path's bytes): `campaign`'s rows of `campaign_map_roads` and the road
    /// effect's rows of `building_effects_junction`.
    pub fn read(schema: &Schema, campaign: &str, list: &dyn Fn(&str) -> Vec<String>, read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Self {
        let mut thresholds: Vec<f64> = table_rows(schema, "campaign_map_roads_tables", list, read)
            .iter()
            .filter(|r| r.get("campaign").is_some_and(|c| c == campaign))
            .filter_map(|r| r.get("threshold")?.parse().ok())
            .collect();
        thresholds.sort_by(f64::total_cmp);
        let values = table_rows(schema, "building_effects_junction_tables", list, read)
            .iter()
            // Attila's `att_effect_building_road`; Thrones' `vik_road_mod` (in the db, given by nothing in vanilla: its roads stay level 0).
            .filter(|r| r.get("effect").is_some_and(|e| e.ends_with("_building_road") || e.ends_with("_road_mod")))
            .filter_map(|r| Some((r.get("building")?.clone(), r.get("value")?.parse::<f64>().ok()?)))
            .fold(HashMap::new(), |mut m: HashMap<String, f64>, (b, v)| {
                *m.entry(b).or_default() += v;
                m
            });
        let superchains: HashMap<String, String> = table_rows(schema, "building_chains_tables", list, read)
            .into_iter()
            .filter_map(|r| Some((r.get("key")?.clone(), r.get("building_superchain")?.clone())))
            .collect();
        let chain_levels = table_rows(schema, "building_levels_tables", list, read)
            .into_iter()
            .filter_map(|r| {
                Some((r.get("level_name")?.clone(), (superchains.get(r.get("chain")?)?.clone(), r.get("level")?.parse::<u32>().ok()?)))
            })
            .collect();
        Self { thresholds, values, chain_levels }
    }

    /// The older per-region level of a road value: how many of the campaign's thresholds it passes (0: none; 1 the first row,
    /// `att_road_lv_1` at 0, which every region reaches).
    pub fn level(&self, value: f64) -> usize {
        self.thresholds.iter().filter(|&&t| value >= t).count()
    }

    /// A road's level at a campaign's start (`ROAD::update_for_startpos`): the 0-based index of the last threshold the value reaches,
    /// equal thresholds merged, compared as the game's f32s; 0 when it reaches none.
    pub fn start_level(&self, value: f64) -> usize {
        let mut t: Vec<f32> = self.thresholds.iter().map(|&t| t as f32).collect();
        t.dedup();
        t.iter().rposition(|&t| value as f32 >= t).unwrap_or(0)
    }
}

/// `tile_upgrades.xml`'s groups: per group, a tile location's upgrade (locations normalised: lower case, backslashes).
#[derive(Clone, Debug, Default)]
pub struct Upgrades {
    pub groups: HashMap<String, HashMap<String, String>>,
}

impl Upgrades {
    pub fn parse(xml: &[u8]) -> Self {
        let root = wce_tile::vegetation::ca_xml::parse(xml);
        let top = if root.name == "TILE_UPGRADES" { Some(&root) } else { root.child("TILE_UPGRADES") };
        let groups = top
            .into_iter()
            .flat_map(|t| t.children.iter())
            .filter(|g| g.name == "UPGRADE_GROUP")
            .filter_map(|g| {
                let ups = g
                    .children
                    .iter()
                    .filter(|u| u.name == "UPGRADE")
                    .filter_map(|u| Some((norm(u.attribute("src")?), u.attribute("dst")?.replace('/', "\\"))))
                    .collect();
                Some((g.attribute("name")?.to_owned(), ups))
            })
            .collect();
        Self { groups }
    }
}

/// A campaign map's hex cells: their regions and roads.
#[derive(Clone, Debug, Default)]
pub struct HexMap {
    pub w: u32,
    pub h: u32,

    /// The world's size (x east, y north).
    pub world: (f64, f64),

    /// The regions' keys by index.
    pub regions: Vec<String>,
    cells: Vec<u8>,
}

impl HexMap {
    /// From `map_data.esf`.
    ///
    /// # Errors
    ///
    /// Not an ESF, or without the world, the regions or the hex cells.
    pub fn read(map_data: &[u8]) -> Result<Self, String> {
        let md = ESF::decode(&mut Cursor::new(map_data), &None).map_err(|e| format!("map_data.esf: {e}"))?;
        let root = as_record(md.root_node()).ok_or("map_data.esf: no root record")?;
        let rd = child(root, "REGIONS_DATA").ok_or("map_data.esf: no REGIONS_DATA")?;
        let world = rd
            .children()
            .iter()
            .find_map(|g| {
                g.iter()
                    .filter_map(|n| match n {
                        NodeType::Coord2d(c) => Some((f64::from(*c.x()), f64::from(*c.y()))),
                        _ => None,
                    })
                    .nth(1)
            })
            .ok_or("map_data.esf: no world size")?;
        let regions = child(rd, "REGIONS_BLOCK")
            .into_iter()
            .flat_map(|b| b.children().iter().flatten().filter_map(as_record))
            .filter(|r| r.name() == "REGION_DATA")
            .map(|r| r.children().first().and_then(|g| g.iter().find_map(str_of)).unwrap_or_default().to_owned())
            .collect();
        let hex = child(rd, "theatres")
            .and_then(|t| child(t, "CAMPAIGN_THEATRE"))
            .and_then(|t| child(t, "HEX_MAP_DATA"))
            .ok_or("map_data.esf: no HEX_MAP_DATA")?;
        let g = hex.children().first().ok_or("map_data.esf: an empty HEX_MAP_DATA")?;
        let dims: Vec<u32> = g.iter().filter_map(u32_of).take(2).collect();
        let cells = g
            .iter()
            .find_map(|n| match n {
                NodeType::U8Array(v) => Some(v.clone()),
                _ => None,
            })
            .ok_or("map_data.esf: HEX_MAP_DATA without its cells")?;
        let [w, h] = dims[..] else { return Err("map_data.esf: HEX_MAP_DATA without its size".to_owned()) };
        if cells.len() != w as usize * h as usize * CELL_BYTES {
            return Err(format!("map_data.esf: {} bytes of hex cells for {w} x {h}", cells.len()));
        }

        Ok(Self { w, h, world, regions, cells })
    }

    fn byte(&self, (c, r): (u32, u32), k: usize) -> u8 {
        self.cells[(r as usize * self.w as usize + c as usize) * CELL_BYTES + k]
    }

    /// A cell's region (its index): the low 9 bits of the cell's first u16 (`HEX_MAP_CELL::m_region_area_index`; the high 7 the area).
    pub fn region(&self, cell: (u32, u32)) -> u16 {
        u16::from_le_bytes([self.byte(cell, 0), self.byte(cell, 1)]) & 0x1ff
    }

    /// A cell's road edges (0: no road).
    pub fn road(&self, cell: (u32, u32)) -> u8 {
        self.byte(cell, 5)
    }

    /// The cell at a world position (x east, y north), as the game finds it (RPFM's `MapScale::cell_at`): raw = world / scale + 4,
    /// columns 6 raw units apart and rows 8, odd columns half a row up; a hex is wider than its column, so in a column's first third the
    /// positions beyond its slanted edges belong to the previous column's cells.
    pub fn cell_at(&self, x: f64, y: f64) -> Option<(u32, u32)> {
        const RAW_OFFSET: f64 = 4.0;
        let sx = self.world.0 / (f64::from(self.w.saturating_sub(1)) * CELL_RAW_WIDTH);
        let sy = self.world.1 / (f64::from(self.h) * CELL_RAW_HEIGHT + CELL_RAW_HEIGHT / 2.0);
        let (raw_x, raw_y) = (x / sx + RAW_OFFSET, y / sy + RAW_OFFSET);
        let columns = raw_x / CELL_RAW_WIDTH;
        let mut column = columns.floor() as i64;
        let up = if column.rem_euclid(2) == 1 { CELL_RAW_HEIGHT / 2.0 } else { 0.0 };
        let rows = (raw_y - up) / CELL_RAW_HEIGHT;
        let mut row = rows.floor() as i64;
        let into_column = (columns - column as f64) * 3.0;
        let from_middle = rows - row as f64 - 0.5;
        if into_column < 1.0 {
            let odd = column.rem_euclid(2);
            if into_column <= from_middle * 2.0 {
                (column, row) = (column - 1, row + odd);
            } else if into_column <= from_middle * -2.0 {
                (column, row) = (column - 1, row + odd - 1);
            }
        }

        let ok = (0..i64::from(self.w)).contains(&column) && (0..i64::from(self.h)).contains(&row);
        ok.then_some((column as u32, row as u32))
    }
}

/// A startpos's season (its calendar's date: `CAMPAIGN_CALENDAR/DATE`, its second number; Attila's main campaign 0, spring, as the game's
/// turn 1 has it) and climate stage (`WORLD/CLIMATE`; 0).
pub fn campaign_start(startpos: &[u8]) -> (Option<u32>, Option<u32>) {
    let Ok(sp) = ESF::decode(&mut Cursor::new(startpos), &None) else { return (None, None) };
    let Some(model) = as_record(sp.root_node()).and_then(|r| child(r, "CAMPAIGN_ENV")).and_then(|r| child(r, "CAMPAIGN_MODEL")) else {
        return (None, None);
    };
    let first = |r: &rpfm_lib::files::esf::RecordNode, n: usize| {
        r.children().first().and_then(|g| g.iter().filter(|x| as_record(x).is_none()).filter_map(u32_of).nth(n))
    };
    let season = child(model, "CAMPAIGN_CALENDAR").and_then(|c| child(c, "DATE")).and_then(|d| first(d, 1));
    let stage = child(model, "WORLD").and_then(|w| child(w, "CLIMATE")).and_then(|c| first(c, 0));
    (season, stage)
}

/// Each region's buildings in a startpos (every slot's, a slot with a cell on the map or not).
///
/// # Errors
///
/// Not an ESF, or without the world's regions.
pub fn region_buildings(startpos: &[u8]) -> Result<HashMap<String, Vec<String>>, String> {
    let sp = ESF::decode(&mut Cursor::new(startpos), &None).map_err(|e| format!("startpos.esf: {e}"))?;
    let root = as_record(sp.root_node()).ok_or("startpos.esf: no root record")?;
    let world = ["CAMPAIGN_ENV", "CAMPAIGN_MODEL", "WORLD"].iter().try_fold(root, |r, n| child(r, n)).ok_or("startpos.esf: no WORLD")?;
    let regions = child(world, "REGION_MANAGER").and_then(|m| child(m, "REGIONS_ARRAY")).ok_or("startpos.esf: no REGIONS_ARRAY")?;
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for region in regions.children().iter().flatten().filter_map(as_record).filter(|r| r.name() == "REGION") {
        for g in region.children() {
            let Some(key) = leaf(g, None, 2).and_then(str_of) else { continue };
            let Some(manager) = g.iter().filter_map(as_record).find(|r| r.name() == "REGION_SLOT_MANAGER") else { continue };
            let list = out.entry(key.to_owned()).or_default();
            let slots = child(manager, "REGION_SLOT_ARRAY")
                .into_iter()
                .flat_map(|a| a.children().iter().flatten().filter_map(as_record))
                .filter(|r| r.name() == "REGION_SLOT");
            for slot in slots {
                list.extend(super::cities::slot_of(slot).1);
            }
        }
    }

    Ok(out)
}

/// An area of `dynamic_resources.esf`: hex cells of a region that take an upgrade group once the region's buildings of a superchain
/// reach a level.
#[derive(Clone, Debug, PartialEq)]
pub struct ResourceArea {
    pub region: usize,
    pub superchain: String,
    pub level: u32,
    pub group: String,

    /// Its cell lists (`REGION_RESOURCE_AREAS_BLOCK`'s arrays, the game's `REGION_DYNAMIC_RESOURCE_AREA_DATA`s): a new campaign farms
    /// one of them.
    pub lists: Vec<Vec<(u16, u16)>>,
}

impl ResourceArea {
    /// Every cell of its lists.
    pub fn cells(&self) -> impl Iterator<Item = (u16, u16)> + '_ {
        self.lists.iter().flatten().copied()
    }
}

/// The areas of a campaign map's `dynamic_resources.esf`.
///
/// # Errors
///
/// Not an ESF, or not `CAMPAIGN_DYNAMIC_RESOURCES`.
pub fn dynamic_resources(esf: &[u8]) -> Result<Vec<ResourceArea>, String> {
    let e = ESF::decode(&mut Cursor::new(esf), &None).map_err(|e| format!("dynamic_resources.esf: {e}"))?;
    let root = as_record(e.root_node())
        .filter(|r| r.name() == "CAMPAIGN_DYNAMIC_RESOURCES")
        .ok_or("dynamic_resources.esf: not CAMPAIGN_DYNAMIC_RESOURCES")?;
    let mut out = vec![];
    for info in root.children().iter().flatten().filter_map(as_record).filter(|r| r.name() == "REGION_RESOURCE_INFO_BLOCK") {
        for g in info.children() {
            let Some(id) = g.iter().find_map(u32_of) else { continue };
            let region = id.wrapping_sub(0xfe00) as usize;
            for areas in g.iter().filter_map(as_record).filter(|r| r.name() == "REGION_RESOURCE_INFO_AREAS_BLOCK") {
                for ag in areas.children() {
                    let mut texts = ag.iter().filter_map(str_of);
                    let (Some(superchain), Some(group)) = (texts.next(), texts.next()) else { continue };
                    let level = ag.iter().find_map(u32_of).unwrap_or(0);
                    let lists = ag
                        .iter()
                        .filter_map(as_record)
                        .filter(|r| r.name() == "REGION_RESOURCE_AREAS_BLOCK")
                        .flat_map(|r| r.children().iter().flatten())
                        .filter_map(|n| match n {
                            NodeType::U16Array(v) => Some(v.as_chunks::<2>().0.iter().map(|c| (c[0], c[1])).collect::<Vec<_>>()),
                            _ => None,
                        })
                        .collect();
                    out.push(ResourceArea { region, superchain: superchain.to_owned(), level, group: group.to_owned(), lists });
                }
            }
        }
    }

    Ok(out)
}

/// The game's farmland tweakers (`REGION_DYNAMIC_RESOURCE_AREA`; Attila's defaults).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FarmTweaks {
    /// `NUM_EXPLORATION_POINTS_ON_AREA_CREATION_MIN` / `_MAX`: the cells a new area explores (50 % each).
    pub explore: (u32, u32),

    /// `AREA_PERCENT_FULL_THRESHOLD_LEVEL_1..3`: the fill (per cent of the list's cells) of the levels 0 to 2.
    pub thresholds: [u32; 3],

    /// `AREA_PERCENT_FILL_LEVEL_CAP_BUILDING_LEVEL_0..3`: the fill an area grows to under a building of each level.
    pub caps: [u32; 4],

    /// `CHANCE_TO_DEVELOP_NEW_HEX`, `CHANCE_TO_OPEN_EXPLORATION_POINT` (per cent), and how a developed hex moves them
    /// (`HEX_DEVELOPED_HEX_DEVELOPMENT_CHANCE_REDUCTION`, `HEX_DEVELOPED_EXPLORATION_POINT_CHANCE_INCREASE`).
    pub develop: u32,
    pub open: u32,
    pub develop_reduction: u32,
    pub open_increase: u32,
}

impl Default for FarmTweaks {
    fn default() -> Self {
        Self {
            explore: (FARM_EXPLORE.0, FARM_EXPLORE.1),
            thresholds: [90, 95, 100],
            caps: [85, 90, 95, 100],
            develop: FARM_CHANCES[0],
            open: FARM_CHANCES[1],
            develop_reduction: FARM_CHANCES[2],
            open_increase: FARM_CHANCES[3],
        }
    }
}

/// The seed of the farmland's draws. The game draws from the campaign's shared random state, so its farmland differs from one new
/// campaign to the next; the view shows one possible start, the same every time.
pub const FARM_SEED: u32 = 0x5743_4531;

/// The campaign's random generator as the game steps it (`m_rand.m_last * 0x343fd + 0x269ec3`, the value's high 16 bits used).
#[derive(Clone, Debug)]
struct GameRand(u32);

impl GameRand {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(0x343fd).wrapping_add(0x269ec3);
        self.0
    }

    /// 0 .. n, the game's way: high halves below `65 536 % n` drawn again.
    fn below(&mut self, n: u32) -> u32 {
        let n = n.max(1);
        let floor = (65_536 % n) << 16;
        loop {
            let x = self.next();
            if x >= floor {
                return (x >> 16) % n;
            }
        }
    }

    /// 0 .. n in a random order (`generate_indices_list`).
    fn shuffled(&mut self, n: usize) -> Vec<usize> {
        let mut v: Vec<usize> = (0..n).collect();
        for i in 1..n {
            let j = self.below(i as u32 + 1) as usize;
            v.swap(i, j);
        }

        v
    }

    /// Where a cell goes in a list of `len` (`(r >> 16) * (len + 1) / 0xffff`, at most `len`).
    fn slot(&mut self, len: usize) -> usize {
        (((self.next() >> 16) as usize * (len + 1)) / 0xffff).min(len)
    }
}

/// A hex cell's six neighbours (odd columns half a row up, row 0 the south edge), those on the map.
fn neighbours((c, r): (u16, u16)) -> Vec<(u16, u16)> {
    let (c, r) = (i32::from(c), i32::from(r));
    let side = if c % 2 == 1 { 1 } else { -1 };
    [(c, r + 1), (c, r - 1), (c - 1, r), (c + 1, r), (c - 1, r + side), (c + 1, r + side)]
        .into_iter()
        .filter_map(|(c, r)| Some((u16::try_from(c).ok()?, u16::try_from(r).ok()?)))
        .collect()
}

/// One area's cells being farmed (`REGION_DYNAMIC_RESOURCE_AREA`): its cell list, the building level it serves, the explored cells.
struct FarmArea<'a> {
    cells: &'a [(u16, u16)],
    level: u32,
    explored: Vec<usize>,
    tw: &'a FarmTweaks,
    zoe: &'a dyn Fn((u16, u16)) -> bool,
}

impl FarmArea<'_> {
    /// The fill in per cent with `extra` more cells (rounded as the game: to the nearest, ties to even).
    fn percent(&self, extra: usize) -> u32 {
        if self.cells.is_empty() {
            return 0;
        }

        ((self.explored.len() + extra) as f32 / self.cells.len() as f32 * 100.0).round_ties_even() as u32
    }

    /// The level the fill reaches: 0 up to the first threshold, 3 past the last.
    fn fill_level(&self) -> u32 {
        let p = self.percent(0);
        self.tw.thresholds.iter().position(|&t| p <= t).map_or(3, |i| i as u32)
    }

    /// Whether one more cell keeps the fill within the building level's threshold.
    fn can_add(&self) -> bool {
        let limit = self.tw.thresholds.get(self.level as usize).copied().unwrap_or(100);
        !self.cells.is_empty() && self.percent(1) <= limit
    }

    fn can_update(&self) -> bool {
        if self.level < self.fill_level() {
            return !self.explored.is_empty();
        }

        let cap = self.tw.caps[(self.level as usize).min(3)];
        self.percent(0) < cap && self.explored.len() < self.cells.len()
    }

    /// The unexplored cells outside the settlement's zone, in a random order.
    fn open_cells(&self, rand: &mut GameRand) -> Vec<usize> {
        rand.shuffled(self.cells.len()).into_iter().filter(|i| !self.explored.contains(i)).collect()
    }

    /// `begin_exploration(true)`: 4 or 8 random cells explored (within the threshold, outside the settlement's zone), then one update.
    fn begin(&mut self, rand: &mut GameRand) {
        let n = if rand.below(101) < 51 { self.tw.explore.0 } else { self.tw.explore.1 } as usize;
        for i in self.open_cells(rand).into_iter().take(n.min(self.cells.len())) {
            if self.can_add() && !(self.zoe)(self.cells[i]) {
                self.explored.push(i);
            }
        }

        self.update(rand);
    }

    /// `update`: |building level - fill level| + 1 tries, each developing a neighbour of an explored cell or opening a new one.
    fn update(&mut self, rand: &mut GameRand) {
        if !self.can_update() {
            return;
        }

        let mut current = self.explored.clone();
        for i in 1..current.len() {
            let j = rand.below(i as u32 + 1) as usize;
            current.swap(i, j);
        }

        let tries = self.level.abs_diff(self.fill_level()) + 1;
        let (mut develop, mut open) = (self.tw.develop, self.tw.open);
        for _ in 0..tries {
            let r = rand.below(101);
            let can = self.can_update();
            if r < develop {
                // A fill past the building's level shrinks instead: not at a campaign's start (the threshold keeps it within).
                if !can || self.level < self.fill_level() || !self.can_add() {
                    continue;
                }

                let mut grown = None;
                'cells: for &ci in &current {
                    let mut around = neighbours(self.cells[ci]);
                    for k in (1..around.len()).rev() {
                        around.swap(k, rand.below(k as u32 + 1) as usize);
                    }

                    for nb in around {
                        let Some(j) = self.cells.iter().position(|&c| c == nb) else { continue };
                        if !self.explored.contains(&j) && !(self.zoe)(nb) {
                            grown = Some(j);
                            break 'cells;
                        }
                    }
                }

                if let Some(j) = grown {
                    self.explored.push(j);
                    let at = rand.slot(current.len());
                    current.insert(at, j);
                    develop = develop.saturating_sub(self.tw.develop_reduction);
                    open += self.tw.open_increase;
                }
            } else if can && self.fill_level() <= self.level && r < develop + open && self.can_add() {
                if let Some(j) = self.open_cells(rand).into_iter().find(|&j| !(self.zoe)(self.cells[j])) {
                    self.explored.push(j);
                    let at = rand.slot(current.len());
                    current.insert(at, j);
                }

                (develop, open) = (self.tw.develop, self.tw.open);
            }
        }
    }
}

/// The farmland of a new campaign, as the game seeds it (`REGION_DYNAMIC_RESOURCES_MANAGER`, `REGION_DYNAMIC_RESOURCE::on_new_game`,
/// `REGION_DYNAMIC_RESOURCE_AREA::begin_exploration`, `::update`) with the draws of [`FARM_SEED`]: per region, for each of its
/// buildings with a superchain and each level from the building's down to 0, the region's first area of that superchain and level
/// (`dynamic_resource_info_for_superchain_and_level`) becomes a resource; each resource picks one of the area's cell lists, explores 4
/// or 8 of its cells and grows once (at the level of the region's first building of the superchain). The explored cells in order,
/// with their upgrade groups; the resources seeded (a building of two levels reaches two areas, two buildings of a superchain one area
/// twice); the areas reached.
pub fn seed_farmland(
    regions: &[String],
    buildings: &HashMap<String, Vec<String>>,
    tables: &RoadTables,
    areas: &[ResourceArea],
    zoe: &dyn Fn((u16, u16)) -> bool,
    tw: &FarmTweaks,
) -> (Vec<((u32, u32), String)>, usize, usize) {
    let mut rand = GameRand(FARM_SEED);
    let mut out = vec![];
    let mut resources_seeded = 0;
    let mut reached = std::collections::HashSet::new();
    for (ri, key) in regions.iter().enumerate() {
        let held: Vec<(&String, u32)> =
            buildings.get(key).into_iter().flatten().filter_map(|b| tables.chain_levels.get(b).map(|(sc, l)| (sc, *l))).collect();
        let mut resources = vec![];
        for &(sc, level) in &held {
            for l in (0..=level).rev() {
                if let Some(a) = areas.iter().find(|a| a.region == ri && a.superchain == *sc && a.level == l) {
                    resources.push(a);
                }
            }
        }

        for a in resources {
            resources_seeded += 1;
            reached.insert(std::ptr::from_ref(a));
            let level = held.iter().find(|(sc, _)| **sc == a.superchain).map_or(0, |(_, l)| *l);
            if a.lists.is_empty() {
                continue;
            }

            let list = &a.lists[rand.shuffled(a.lists.len())[0]];
            let mut area = FarmArea { cells: list, level, explored: vec![], tw, zoe };
            area.begin(&mut rand);
            out.extend(area.explored.iter().map(|&i| ((u32::from(list[i].0), u32::from(list[i].1)), a.group.clone())));
        }
    }

    (out, resources_seeded, reached.len())
}

/// The hex cells of the settlements' zones of exclusion at the start, what a new campaign's farmland leaves out
/// (`REGION_DYNAMIC_RESOURCE_AREA::position_is_in_settlement_zoe`: the cell's region's settlement's `m_zone_of_exclusion`). The game
/// starts it from the main slot's and the port's zones (`SETTLEMENT_EXPANSION_MANAGER::campaign_process_setup_initial_zoe`, grown to
/// one piece by `SETTLEMENT_ZOE_CONTROLLER::expand_to_contain`) and grows it as slots link; here (an approximation): the cells of the
/// zones of the slots linked at the start ([`super::cities`]' sprawl) and the slots' footprints.
fn settlement_zones(map_data: &[u8], startpos: &[u8]) -> std::collections::HashSet<(u16, u16)> {
    let Ok(c) = super::cities::read(map_data, startpos, &super::cities::DisplayTables::default()) else { return Default::default() };
    let footprints = c.hexes.iter().filter(|(_, v)| v[0] != 0).map(|(k, _)| *k);
    c.sprawl.iter().map(|p| p.cell).chain(footprints).collect()
}

/// A `pathfinding.ppd` road at the start: its value, its level and its hex cells (in the file's order).
#[derive(Clone, Debug, Default)]
pub struct StartRoad {
    pub value: f64,
    pub level: usize,
    pub cells: Vec<(u32, u32)>,
}

/// The roads and farmland of a campaign at its start, and the swaps that draw them.
#[derive(Clone, Debug, Default)]
pub struct CampaignRoads {
    pub hex: HexMap,

    /// Per region index its road value (the `BASIC_ROADS` bonus of its buildings).
    pub values: Vec<f64>,

    /// Per region index its level by the editor's older rule (the thresholds it reaches, 1-based): the start view's roads on a map
    /// without a `pathfinding.ppd`, at most [`START_LEVEL`].
    pub levels: Vec<usize>,

    /// The map's `pathfinding.ppd` roads at their start levels, in the file's order (none: the map has no ppd, or it doesn't read).
    pub roads: Option<Vec<StartRoad>>,
    pub upgrades: Upgrades,

    /// The farmland's explored hex cells and their upgrade groups, in the order the game changes them (one possible start: see
    /// [`seed_farmland`]).
    pub farms: Vec<((u32, u32), String)>,

    /// The resources a new campaign seeds ([`seed_farmland`]), and the areas no building reaches.
    pub areas_on: usize,
    pub areas_off: usize,

    /// The campaign's start: its season (`seasons`' order: 0 spring, 1 summer, 2 autumn, 3 winter; `CAMPAIGN_CALENDAR/DATE`'s second
    /// number) and its climate stage (`WORLD/CLIMATE`, Attila's changing climate: the snow masks `snow_mask_<season><stage + 1>`).
    pub start_season: Option<u32>,
    pub climate_stage: Option<u32>,

    /// What could not be read as it should (a `pathfinding.ppd` that doesn't read).
    pub notes: Vec<String>,
}

impl CampaignRoads {
    /// From the map's hexes, the startpos's buildings, the db, the upgrade groups, the farmland areas, the settlements' zones of effect
    /// (`zoe`: whether a hex cell is in one) and the map's `pathfinding.ppd` when it has one.
    pub fn new(
        hex: HexMap,
        buildings: &HashMap<String, Vec<String>>,
        tables: &RoadTables,
        upgrades: Upgrades,
        areas: &[ResourceArea],
        zoe: &dyn Fn((u16, u16)) -> bool,
        ppd: Option<&Pathfinding>,
    ) -> Self {
        let value_of = |key: &str| buildings.get(key).map_or(0.0, |b| b.iter().filter_map(|b| tables.values.get(b)).sum::<f64>());
        let values: Vec<f64> = hex.regions.iter().map(|r| value_of(r)).collect();
        let levels = values.iter().map(|&v| tables.level(v)).collect();

        // A road's value: the highest pair's mean (`ROAD::update_for_startpos`); a pair with a region the game lacks counts 0.
        let roads = ppd.map(|p| {
            p.roads
                .iter()
                .map(|road| {
                    let pair = |a: u16| p.region(a).map_or(0.0, value_of);
                    let value = road.pairs.iter().map(|&(a, b)| (pair(a) + pair(b)) * 0.5).fold(0.0, f64::max);
                    let cells = road.edges.iter().map(|&(c, r, _)| (u32::from(c), u32::from(r))).collect();
                    StartRoad { value, level: tables.start_level(value), cells }
                })
                .collect()
        });

        let (farms, areas_on, reached) = seed_farmland(&hex.regions, buildings, tables, areas, zoe, &FarmTweaks::default());
        let areas_off = areas.len().saturating_sub(reached);
        Self { hex, values, levels, roads, upgrades, farms, areas_on, areas_off, start_season: None, climate_stage: None, notes: vec![] }
    }

    /// How many roads are at each level (the ppd's roads), else how many regions (the older per-region rule).
    pub fn level_counts(&self) -> Vec<usize> {
        let levels: Vec<usize> = match &self.roads {
            Some(r) => r.iter().map(|r| r.level).collect(),
            None => self.levels.clone(),
        };
        let mut n = vec![0; levels.iter().max().map_or(1, |m| m + 1)];
        for l in levels {
            n[l] += 1;
        }

        n
    }

    /// A region's level by key (the older per-region rule).
    pub fn level_of(&self, region: &str) -> Option<usize> {
        self.hex.regions.iter().position(|r| r == region).map(|i| self.levels[i])
    }

    /// The map cell (`w` x `h`, row 0 the north edge) holding a hex cell's centre (RPFM's `world_position`).
    fn map_cell_of(&self, (c, r): (u32, u32), (w, h): (u32, u32)) -> (i32, i32) {
        let sx = self.hex.world.0 / (f64::from(self.hex.w.saturating_sub(1)) * CELL_RAW_WIDTH);
        let sy = self.hex.world.1 / (f64::from(self.hex.h) * CELL_RAW_HEIGHT + CELL_RAW_HEIGHT / 2.0);
        let x = f64::from(c) * CELL_RAW_WIDTH * sx;
        let y = f64::from(r) * CELL_RAW_HEIGHT * sy + if c % 2 == 1 { CELL_RAW_HEIGHT / 2.0 * sy } else { 0.0 };
        ((x / self.hex.world.0 * f64::from(w)).floor() as i32, ((1.0 - y / self.hex.world.1) * f64::from(h)).floor() as i32)
    }

    /// The upgrades the game applies at the start, in its order: a map cell (where a hex cell's centre lies) and a group. The roads
    /// (`CAMPAIGN_PATHFINDER::update_road_levels`, `ROAD::update_road_level`): the ppd's roads in order, level-0 roads skipped, each
    /// road's edges in order; a cell whose level changes from `old` to `new` applies `road<old>_to_road<new>`
    /// (`CAMPAIGN_TERRAIN_DISPLAY::update_road_level`), so a cell on two roads takes the later road's level. Then the farmland's
    /// explored cells (`change_resource_tile`).
    pub fn upgrade_events(&self, size: (u32, u32)) -> Vec<(MapCell, String)> {
        let mut out = vec![];
        let mut at: HashMap<(u32, u32), usize> = HashMap::new();
        for road in self.roads.iter().flatten().filter(|r| r.level > 0) {
            for &cell in &road.cells {
                let old = at.insert(cell, road.level).unwrap_or(0);
                if old != road.level {
                    out.push((self.map_cell_of(cell, size), format!("road{old}_to_road{}", road.level)));
                }
            }
        }

        out.extend(self.farms.iter().map(|(cell, g)| (self.map_cell_of(*cell, size), g.clone())));
        out
    }

    /// Per map cell, the highest road level (at most [`START_LEVEL`]) of the road hex cells whose centre lies in it: the older
    /// per-region rule, for a map without a `pathfinding.ppd`.
    fn region_road_cells(&self, size: (u32, u32)) -> HashMap<MapCell, usize> {
        let mut roads: HashMap<(i32, i32), usize> = HashMap::new();
        for r in 0..self.hex.h {
            for c in 0..self.hex.w {
                if self.hex.road((c, r)) != 0 {
                    let level = self.levels.get(usize::from(self.hex.region((c, r)))).copied().unwrap_or(0).min(START_LEVEL);
                    let e = roads.entry(self.map_cell_of((c, r), size)).or_default();
                    *e = (*e).max(level);
                }
            }
        }

        roads
    }

    /// The map with the start's upgrades applied (the others as they are); the numbers of road and of farmland tiles swapped. Each
    /// upgrade swaps the tiles holding its map cell whose current tile its group lists (`TERRAIN_SCENE_NODE::upgrade_tile`), so a tile
    /// once upgraded takes only the groups of its new tile.
    pub fn apply(&self, m: &PlacedMap) -> (PlacedMap, usize, usize) {
        let mut out = m.clone();
        let size = (m.width, m.height);
        let cells_of = |r: [i32; 4]| (r[1]..r[3]).flat_map(move |y| (r[0]..r[2]).map(move |x| (x, y)));
        let mut swapped: Vec<Option<bool>> = vec![None; out.placements.len()];
        if self.roads.is_none() {
            // The older rule: the highest level of the road cells' centres in the tile, `road0_to_road<n>`, the highest group there is.
            let roads = self.region_road_cells(size);
            for (i, p) in out.placements.iter_mut().enumerate() {
                let loc = norm(&p.location);
                let level = if loc.starts_with(BASE_SET) { cells_of(p.rect()).filter_map(|c| roads.get(&c)).copied().max() } else { None };
                let Some(level) = level.filter(|&l| l > 0) else { continue };
                let top = (1..=level).rev().find(|n| self.upgrades.groups.contains_key(&format!("road0_to_road{n}"))).unwrap_or(0);
                if let Some(dst) = self.upgrades.groups.get(&format!("road0_to_road{top}")).and_then(|g| g.get(&loc)) {
                    p.location.clone_from(dst);
                    swapped[i] = Some(true);
                }
            }
        }

        // The tiles any group can change, by the map cells they cover.
        let sources: std::collections::HashSet<&String> = self.upgrades.groups.values().flat_map(|g| g.keys()).collect();
        let mut by_cell: HashMap<MapCell, Vec<usize>> = HashMap::new();
        for (i, p) in out.placements.iter().enumerate() {
            if sources.contains(&norm(&p.location)) {
                for c in cells_of(p.rect()) {
                    by_cell.entry(c).or_default().push(i);
                }
            }
        }

        for (cell, group) in self.upgrade_events(size) {
            let Some(g) = self.upgrades.groups.get(&group) else { continue };
            for &i in by_cell.get(&cell).into_iter().flatten() {
                let p = &mut out.placements[i];
                if let Some(dst) = g.get(&norm(&p.location)) {
                    p.location.clone_from(dst);
                    swapped[i].get_or_insert(group.starts_with("road"));
                }
            }
        }

        let roads = swapped.iter().filter(|s| **s == Some(true)).count();
        let farmed = swapped.iter().filter(|s| **s == Some(false)).count();
        (out, roads, farmed)
    }
}

/// A campaign's roads and farmland from its files: `map_data.esf`, the startpos, `tile_upgrades.xml`, the db, and the map's
/// `dynamic_resources.esf` and `pathfinding.ppd` when it has them.
///
/// # Errors
///
/// A file can't be read as it should.
pub fn read(
    map_data: &[u8],
    startpos: &[u8],
    tile_upgrades: &[u8],
    tables: &RoadTables,
    dynamic: Option<&[u8]>,
    pathfinding: Option<&[u8]>,
) -> Result<CampaignRoads, String> {
    let areas = dynamic.map(dynamic_resources).transpose()?.unwrap_or_default();
    // A ppd that doesn't read: the older per-region rule, noted.
    let (ppd, notes) = match pathfinding.map(Pathfinding::read) {
        Some(Ok(p)) => (Some(p), vec![]),
        Some(Err(e)) => (None, vec![format!("{e}: the roads by the older per-region rule")]),
        None => (None, vec![]),
    };
    let zoe = settlement_zones(map_data, startpos);
    let mut roads = CampaignRoads::new(
        HexMap::read(map_data)?,
        &region_buildings(startpos)?,
        tables,
        Upgrades::parse(tile_upgrades),
        &areas,
        &|c| zoe.contains(&c),
        ppd.as_ref(),
    );
    (roads.start_season, roads.climate_stage) = campaign_start(startpos);
    roads.notes = notes;
    Ok(roads)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_by_threshold() {
        let t = RoadTables { thresholds: vec![0.0, 10.0, 40.0], ..Default::default() };
        assert_eq!(
            [t.level(-1.0), t.level(0.0), t.level(9.9), t.level(10.0), t.level(39.0), t.level(40.0), t.level(95.0)],
            [0, 1, 1, 2, 2, 3, 3]
        );
    }

    #[test]
    fn start_levels_are_zero_based_with_equal_thresholds_merged() {
        let t = RoadTables { thresholds: vec![0.0, 10.0, 10.0, 40.0], ..Default::default() };
        assert_eq!(
            [t.start_level(-1.0), t.start_level(0.0), t.start_level(9.9), t.start_level(17.5), t.start_level(40.0), t.start_level(95.0)],
            [0, 0, 0, 1, 2, 2]
        );
    }

    #[test]
    fn a_cell_on_two_roads_takes_the_later_level() {
        let hex = HexMap { w: 4, h: 3, world: (18.0, 28.0), regions: vec![], cells: vec![0; 4 * 3 * CELL_BYTES] };
        let road = |level, cells: Vec<(u32, u32)>| StartRoad { value: 0.0, level, cells };
        let roads = CampaignRoads {
            hex,
            roads: Some(vec![road(1, vec![(0, 0), (1, 0)]), road(0, vec![(2, 0)]), road(2, vec![(1, 0), (2, 0)])]),
            ..Default::default()
        };
        let groups: Vec<String> = roads.upgrade_events((4, 4)).into_iter().map(|(_, g)| g).collect();
        assert_eq!(groups, ["road0_to_road1", "road0_to_road1", "road1_to_road2", "road0_to_road2"]);
    }

    #[test]
    fn farmland_seeds_a_few_cells_of_one_list_the_same_every_time() {
        // One region with a level-1 agriculture building; one area of level 1 with two lists of 40 cells in a row.
        let list = |r: u16| (0..40).map(|c| (c, r)).collect::<Vec<_>>();
        let areas =
            [ResourceArea { region: 0, superchain: "farms".into(), level: 1, group: "farmland".into(), lists: vec![list(0), list(5)] }];
        let tables =
            RoadTables { chain_levels: [("farm_2".to_owned(), ("farms".to_owned(), 1))].into_iter().collect(), ..Default::default() };
        let buildings = [("r".to_owned(), vec!["farm_2".to_owned()])].into_iter().collect();
        let seed = || seed_farmland(&["r".to_owned()], &buildings, &tables, &areas, &|c| c.0 < 3, &FarmTweaks::default());
        let (cells, seeded, reached) = seed();
        assert_eq!((seeded, reached), (1, 1));
        // 4 or 8 explored, then |1 - 0| + 1 growth tries; one list only, none in the zone.
        assert!((5..=10).contains(&cells.len()), "{} cells", cells.len());
        assert!(cells.iter().all(|((c, r), g)| g == "farmland" && *c >= 3 && *r == cells[0].0.1));
        assert_eq!(seed().0, cells);
    }

    #[test]
    fn upgrades_parse_by_group() {
        let xml = b"<TILE_UPGRADES>\n<UPGRADE_GROUP name='road0_to_road2'>\n<UPGRADE src='terrain\\tiles\\campaign\\roads_climate\\2x2_endpiece_l' dst='terrain\\tiles\\campaign\\roads_stone\\2x2_endpiece_l' />\n</UPGRADE_GROUP>\n</TILE_UPGRADES>";
        let u = Upgrades::parse(xml);
        assert_eq!(
            u.groups["road0_to_road2"]["terrain\\tiles\\campaign\\roads_climate\\2x2_endpiece_l"],
            "terrain\\tiles\\campaign\\roads_stone\\2x2_endpiece_l"
        );
    }

    #[test]
    fn cells_by_world_position() {
        let hex = HexMap { w: 4, h: 3, world: (18.0, 28.0), regions: vec![], cells: vec![0; 4 * 3 * CELL_BYTES] };
        // 6 x 8 raw units a cell, the world 18 x 28 raw (3 columns' width past the first, 3.5 rows): a raw unit a world unit. A cell's
        // centre (RPFM's `world_position`: column * 6, row * 8, odd columns 4 up) is in it.
        for (c, r) in [(0u32, 0u32), (1, 0), (1, 1), (2, 2), (3, 2)] {
            let (x, y) = (f64::from(c) * 6.0, f64::from(r) * 8.0 + if c % 2 == 1 { 4.0 } else { 0.0 });
            assert_eq!(hex.cell_at(x, y), Some((c, r)), "the centre of {c}, {r}");
        }

        // Half a column right of a cell's centre is still in it (a hex is 8 raw units across); beyond the map, none.
        assert_eq!(hex.cell_at(3.0, 0.0), Some((0, 0)));
        assert_eq!(hex.cell_at(-5.0, 0.0), None);
    }
}
