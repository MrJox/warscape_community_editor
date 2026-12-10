//! A campaign's settlements as the game shows them at its start: each settlement slot's building, from the startpos, as the model the
//! settlement display tables give it, at the slot's cell of the campaign map. Attila's and Thrones' startposes (the same records) and
//! Rome 2's (its slots' `BUILDING_MANAGER/BUILDING`, which names the building's faction; its display tables link a building level to
//! a model by the id row's `key` and `display_building_key`): `cities_check` on `main_attila` 517 models, `vik_attila` 353,
//! Rome 2's `main_rome` (map `main_rome_map`) 316.
//!
//! The sources, as RPFM's startpos code reads them (`rpfm_extensions::startpos`: `settlements`, `extract::regions`, `coords`):
//! - the campaign map's `map_data.esf`: the world's size (`REGIONS_DATA`'s second `Coord2d`; 678.5 x 556.14 on `main_attila_map`), the hex
//!   grid (`HEX_MAP_DATA`: 1016 x 720), and per region with a settlement (`REGION_DATA/SETTLEMENT_INFO`) its slots' cells: the main
//!   slot and the secondary ones (`SLOT_ARRAY_BLOCK`'s groups, each its first `SLOT_POSITIONS_BLOCK` cell), the port
//!   (`PORT_POSITIONS_BLOCK`);
//! - the startpos (`data/campaigns/<campaign>/startpos.esf`, a loose file): per region (`WORLD/REGION_MANAGER/REGIONS_ARRAY/REGION`) its
//!   key (`^+2`), its owner (`SETTLEMENT+9`, a faction's runtime id: `FACTION` `^+1`, its key `^+2`) and its slots
//!   (`REGION_SLOT_MANAGER/REGION_SLOT_ARRAY/REGION_SLOT`: the type `REGION_BUILDING_MANAGER+3`, the building
//!   `REGION_BUILDING_MANAGER/BUILDING_BASE` `^+2`), the main slot first, then the port, then the secondary ones;
//! - the db: `factions` (subculture), `cultures_subcultures` (culture), `campaign_settlement_display_building_ids` (a building level's
//!   model id, by faction, subculture or culture, else for all), `campaign_settlement_display_buildings` (a model id's file, its
//!   normal state: not slum, sieged or blockaded).
//!
//! A slot's cell: the map data's by the slot's kind (`primary` the main cell, `port` the port's, `secondary` the next secondary one: a
//! region without a port has no port slot, its secondary slots start at index 1), else the startpos's own
//! (`SETTLEMENT/SETTLEMENT_EXPANSION_MANAGER/SETTLEMENT_EXPANSION_MAP_DATA`'s `SLOT_MAP_DATA`: index 0 the main slot, 1 the port, then
//! the secondary ones; 65535 unset). Both agree on all 745 slots of `main_attila` that have both.
//!
//! Aqueducts: `campaign_settlement_display_aqueducts` (a model, a world position, a clockwise rotation, by region), shown for the regions
//! with a building of `has_aqueduct` (`main_attila`: Ravenna's one of 62 rows).
//!
//! A leaf's name is RPFM's: `NAME+n` the n-th leaf after the record `NAME` in its group (records skipped), `^+n` the n-th before any.
//!
//! Positions: a cell's world position is its top-left corner (RPFM's `MapScale::world_position`; odd columns half a cell down), x east and
//! y north over the world's size, the same frame as the forests' `trees.campaign_tree_list` (`terrain_tool::prop_models`). A model
//! stands at its cell's centre, turned by its sixths; the sprawl and the walls follow the game's start (`read`).

use std::collections::HashMap;
use std::io::Cursor;

use rpfm_lib::files::db::DB;
use rpfm_lib::files::esf::{ESF, NodeType, RecordNode};
use rpfm_lib::files::{Decodeable, DecodeableExtraData};
use rpfm_lib::schema::Schema;

/// Raw map units a cell, across and down; raw units past the world's origin.
pub(crate) const CELL_RAW_WIDTH: f64 = 6.0;
pub(crate) const CELL_RAW_HEIGHT: f64 = 8.0;

/// A slot of a settlement.
#[derive(Clone, Debug, PartialEq)]
pub struct CitySlot {
    pub region: String,

    /// Its place in the region's slots (0 the main settlement, 1 the port, then the secondary ones).
    pub index: usize,

    /// The slot's type (`REGION_BUILDING_MANAGER+3`: `primary`, `port`, `secondary`...).
    pub kind: String,

    /// Its hex cell (column, row).
    pub cell: (u16, u16),

    /// Its cell's centre in world units (x east, y north).
    pub world: (f64, f64),

    /// The building in it, if any.
    pub building: Option<String>,

    /// The model the display tables give the building for the region's owner (a packs path, lower case, `/`).
    pub model: Option<String>,

    /// Its building's turn in sixths, clockwise seen from above as the sprawl's (the game's `SETTLEMENT_EXPANSION_SLOT` turn, set when a
    /// campaign starts: fn 0x10a4c230): a port's from the water around its anchor (`port_turn`); a main or secondary slot's is a draw of
    /// the campaign's shared random state, not reproducible (DEVIATION: `land_turn`, the game's draw on a seed of the slot's own).
    pub turn: u32,
}

/// A campaign's settlements.
#[derive(Clone, Debug, Default)]
pub struct Cities {
    /// The world's size (x, y).
    pub world: (f64, f64),

    /// The hex grid (columns, rows).
    pub grid: (u32, u32),

    /// World units a settlement model unit (the models' footprint decal against the map's hexes: 0.405 on `main_attila_map`).
    pub model_scale: f64,

    pub slots: Vec<CitySlot>,

    /// The aqueducts of the regions with an aqueduct building.
    pub aqueducts: Vec<Aqueduct>,

    /// The settlements' sprawl at the start: every sprawl cell in the zone of a linked slot, at its start level (`sprawl_level`).
    pub sprawl: Vec<SprawlPiece>,

    /// Every sprawl hex record of the startpos (`SPRAWL_HEX_MAP_DATA`) by its cell: in a footprint, in a zone, water, the road shape and
    /// rotation, the coast shape and rotation, the map's road and river edge masks, the road mask (the slots' own cells included: what
    /// their buildings' turns are looked for in).
    pub hexes: HashMap<(u16, u16), [i64; 10]>,

    /// Each region's owner at the start (its settlement's faction key; none for an abandoned one): its walls' flags take its banner.
    pub owners: HashMap<String, String>,

    /// What was not found (counts by reason).
    pub notes: Vec<String>,
}

impl Cities {
    /// A hex cell's centre in world units (x east, y north): as the read places the slots (RPFM's `world_position`).
    #[must_use]
    pub fn cell_centre(&self, (c, r): (u32, u32)) -> (f64, f64) {
        let raw_w = f64::from(self.grid.0.saturating_sub(1)) * CELL_RAW_WIDTH;
        let raw_h = f64::from(self.grid.1) * CELL_RAW_HEIGHT + CELL_RAW_HEIGHT / 2.0;
        let (sx, sy) = (self.world.0 / raw_w, self.world.1 / raw_h);
        let x = f64::from(c) * CELL_RAW_WIDTH * sx;
        let y = f64::from(r) * CELL_RAW_HEIGHT * sy + if c % 2 == 1 { CELL_RAW_HEIGHT / 2.0 * sy } else { 0.0 };
        (x, y)
    }
}

/// A sprawl piece: a sprawl cell's model, turned by `turn` sixths of a turn clockwise seen from above (the game's `FUN_10b29d90`: the
/// hex's rotation byte times 60 degrees).
#[derive(Clone, Debug, PartialEq)]
pub struct SprawlPiece {
    pub region: String,
    pub cell: (u16, u16),
    pub world: (f64, f64),
    /// `sprawl_edge_<shape digits>`, `sea_sprawl_edge_<digits>`, `sea_sprawl_default`; the walls' `wall_`, `gatehouse_`,
    /// `river_gatehouse_<digits>[_inverse]`, `tower`, `end_tower` ([`SprawlPiece::is_wall`]).
    pub piece: String,
    pub level: u32,
    pub turn: u32,
    pub model: Option<String>,
}

impl SprawlPiece {
    /// A piece of the walls: the game stands them 0.01 world units over the ground (`CAMPAIGN_SETTLEMENT_DISPLAY::draw_walls`: the hex's
    /// elevation + 0.01, a tower's the mean of its two hexes').
    #[must_use]
    pub fn is_wall(&self) -> bool {
        ["wall_", "gatehouse_", "river_gatehouse_", "tower", "end_tower"].iter().any(|k| self.piece.starts_with(k))
    }
}

/// A hex's neighbour in the game's direction `i` (0 .. 5, fn 0x10a67bc0: bit 1 << i; RPFM's clockwise order): (c, r + 1), (c + 1, r +
/// odd), (c + 1, r - 1 + odd), (c, r - 1), (c - 1, r - 1 + odd), (c - 1, r + odd), odd the column's parity.
fn game_neighbour((c, r): (u16, u16), i: u32) -> Option<(u16, u16)> {
    let (c, r) = (i32::from(c), i32::from(r));
    let odd = c & 1;
    let (dc, dr) = [(0, 1), (1, odd), (1, odd - 1), (0, -1), (-1, odd - 1), (-1, odd)][i as usize % 6];
    Some((u16::try_from(c + dc).ok()?, u16::try_from(r + dr).ok()?))
}

/// A port's turn as the game sets it when a campaign starts (fn 0x10a4c230, RenderDoc capture A's nine ports agreeing): the first
/// direction whose neighbour and the next one clockwise are both water sprawl cells, else 0.
fn port_turn(anchor: (u16, u16), water: &dyn Fn((u16, u16)) -> bool) -> u32 {
    (0..6).find(|&i| game_neighbour(anchor, i).is_some_and(water) && game_neighbour(anchor, (i + 1) % 6).is_some_and(water)).unwrap_or(0)
}

/// A main or secondary slot's turn (and a sprawl hex's without a road shape: `index` its cell). The game's is a draw of the campaign's
/// shared random state (`x = x * 0x343fd + 0x269ec3`, turn `min((x >> 16) * 6 / 0xffff, 5)`), seeded when a new campaign starts from
/// the time (`FRONT_END::start_campaign` -> `EMPIREUTILITY::random_seed()`), not from the startpos, and shared with every other draw
/// of the new campaign: two new campaigns of one start differ, not reproducible. DEVIATION: the same draw on a seed of the slot's own
/// (its region's key and index), so that each slot keeps a turn.
fn land_turn(region: &str, index: usize) -> u32 {
    let seed = region.bytes().chain((index as u32).to_le_bytes()).fold(0x811c_9dc5u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
    let x = seed.wrapping_mul(0x343fd).wrapping_add(0x0026_9ec3);
    (((x >> 16) & 0xffff) * 6 / 0xffff).min(5)
}

/// A piece's name for an edge shape (`FUN_10af6ae0`): its edges' numbers, 1 to 6 (`sprawl_edge_0` without one).
fn shape_digits(shape: u32) -> String {
    let d: String = (0..6).filter(|k| shape & (1 << k) != 0).map(|k| char::from(b'1' + k as u8)).collect();
    if d.is_empty() { "0".to_owned() } else { d }
}

/// An aqueduct of `campaign_settlement_display_aqueducts`: shown while its region has a building with `has_aqueduct`
/// (`building_levels`: `att_bld_roman_water_aqueducts_2` to `_4`).
#[derive(Clone, Debug, PartialEq)]
pub struct Aqueduct {
    pub region: String,

    /// A packs path, lower case, `/`.
    pub model: String,

    /// World units (x east, y north), as the slots'.
    pub world: (f64, f64),

    /// `position_z_height` (not used: the model stands on the ground).
    pub height: f64,

    /// Clockwise seen from above, radians.
    pub rotation: f64,
}

pub(crate) fn as_record(n: &NodeType) -> Option<&RecordNode> {
    match n {
        NodeType::Record(r) => Some(r),
        _ => None,
    }
}

pub(crate) fn child<'a>(r: &'a RecordNode, name: &str) -> Option<&'a RecordNode> {
    r.children().iter().flatten().filter_map(as_record).find(|c| c.name() == name)
}

pub(crate) fn u32_of(n: &NodeType) -> Option<u32> {
    match n {
        NodeType::U8(v) => Some(u32::from(*v)),
        NodeType::U16(v) => Some(u32::from(*v)),
        NodeType::U32(v) => Some(*v.value()),
        NodeType::I32(v) => u32::try_from(*v.value()).ok(),
        _ => None,
    }
}

pub(crate) fn str_of(n: &NodeType) -> Option<&str> {
    match n {
        NodeType::Ascii(v) | NodeType::Utf16(v) => Some(v),
        _ => None,
    }
}

/// The `n`-th leaf (1-based) after the record `after` in a group (`None`: before any record), records skipped (RPFM's `NAME+n`, `^+n`).
pub(crate) fn leaf<'a>(group: &'a [NodeType], after: Option<&str>, n: usize) -> Option<&'a NodeType> {
    let start = match after {
        None => 0,
        Some(name) => group.iter().position(|c| as_record(c).is_some_and(|r| r.name() == name))? + 1,
    };

    group[start..].iter().take_while(|c| after.is_some() || as_record(c).is_none()).filter(|c| as_record(c).is_none()).nth(n - 1)
}

/// A main slot's building of a major settlement by its name: Attila's and TDD's `_major_` chains, Thrones' great halls,
/// `vik_great_hall_<n>`, one in each of its 33 provinces (capture V2: Anglesey's walled). The stand-in for a province capital
/// ([`DisplayTables::is_capital`]) when the db's provinces aren't read.
fn is_major(building: &str) -> bool {
    building.contains("_major_") || building.contains("great_hall")
}

/// A `FACTION` record group's key: its first text (Attila's and TDD's `^+2`; Thrones' after a `CAMPAIGN_EFFECT_BUNDLES` record, which
/// comes between the runtime id and the key: read as `^+2`, every Thrones faction had no key, as the rebels, and its map no borders).
pub(crate) fn faction_key(group: &[NodeType]) -> Option<&str> {
    group.iter().filter(|n| as_record(n).is_none()).find_map(str_of)
}

/// The first cell of a record of one cell a group (two `U16` leaves each).
fn first_cell(r: &RecordNode) -> Option<(u16, u16)> {
    r.children().iter().find_map(|g| {
        let mut v = g.iter().filter_map(|n| match n {
            NodeType::U16(x) => Some(*x),
            _ => None,
        });
        Some((v.next()?, v.next()?))
    })
}

/// A startpos slot's type (`primary`, `port`, `secondary`...), its building and the building's creator faction (`faction_creator`,
/// whose building set the building's model comes from): Attila's and Thrones' `REGION_BUILDING_MANAGER+3` and
/// `REGION_BUILDING_MANAGER/BUILDING_BASE` `^+2` (its creator `^+5`, `BUILDING_BASE::write_to_file`: index, level, health, max
/// health, creator, government); Rome 2's `BUILDING_MANAGER+3` and `BUILDING_MANAGER/BUILDING` `^+4` (its faction `^+5`).
pub(crate) fn slot_of(slot: &RecordNode) -> (String, Option<String>, Option<String>) {
    let Some(sg) = slot.children().first() else { return (String::new(), None, None) };
    let text = |n: Option<&NodeType>| n.and_then(str_of).filter(|s| !s.is_empty()).map(str::to_owned);
    if let Some(m) = child(slot, "REGION_BUILDING_MANAGER") {
        let bg = child(m, "BUILDING_BASE").and_then(|b| b.children().first());
        let (building, creator) = (bg.and_then(|bg| text(leaf(bg, None, 2))), bg.and_then(|bg| text(leaf(bg, None, 5))));
        return (text(leaf(sg, Some("REGION_BUILDING_MANAGER"), 3)).unwrap_or_default(), building, creator);
    }

    if let Some(m) = child(slot, "BUILDING_MANAGER") {
        let b = child(m, "BUILDING").and_then(|b| b.children().first());
        return (
            text(leaf(sg, Some("BUILDING_MANAGER"), 3)).unwrap_or_default(),
            b.and_then(|bg| text(leaf(bg, None, 4))),
            b.and_then(|bg| text(leaf(bg, None, 5))),
        );
    }

    (String::new(), None, None)
}

/// A startpos slot's abandoned state: its `REGION_BUILDING_MANAGER`'s `m_is_abandoned` and `m_has_ever_changed_building`, the last two
/// fields `operator<<(REGION_BUILDING_MANAGER)` writes (Attila: every slot of its ruined regions at the start, `att_reg_dacia_apulum`
/// among them); (false, false) for another layout (Rome 2's `BUILDING_MANAGER`).
pub(crate) fn slot_abandoned(slot: &RecordNode) -> (bool, bool) {
    let Some(g) = child(slot, "REGION_BUILDING_MANAGER").and_then(|m| m.children().first()) else { return (false, false) };
    let last: Vec<&NodeType> = g.iter().filter(|n| as_record(n).is_none()).rev().take(2).collect();
    match last[..] {
        [NodeType::Bool(changed), NodeType::Bool(abandoned)] => (*abandoned.value(), *changed.value()),
        _ => (false, false),
    }
}

/// The game's edge connection types (`sprawl_hex_edge_connection_type_ids`): the shapes a piece is named by (`1_4` is 9).
const CONNECTION_TYPES: [u32; 14] = [0, 1, 3, 5, 7, 9, 11, 15, 19, 21, 23, 27, 31, 63];

/// An edge mask as a connection type and its clockwise turn in sixths, as `SETTLEMENT_EXPANSION_SPRAWL_HEX::set_wall_info` finds them
/// (for the wall and for the sprawl under it): the mask turned back a sixth at a time (bit 0 to bit 5) until it is one of
/// [`CONNECTION_TYPES`], the turn the steps taken; (0, 0) for an empty mask.
fn connection_type(mask: u32) -> (u32, u32) {
    let mask = mask & 63;
    if mask == 0 {
        return (0, 0);
    }
    let mut m = mask;
    for k in 0..6 {
        if CONNECTION_TYPES.contains(&m) {
            return (m, k);
        }
        m = (m >> 1) | ((m & 1) << 5);
    }
    (0, 0)
}

/// A hex of a settlement's sprawl map (`SPRAWL_HEX_MAP_DATA`): its road edges (`m_road_connections`, field 4), road and river edges
/// (`m_edge_connections`, field 7), on the sea (`m_is_on_sea`, field 6) and its edges to the sea (`m_sea_connections`, field 11).
struct CellInfo {
    road_edges: i64,
    road_mask: i64,
    water: bool,
    sea_edges: i64,
}

/// An entry of a settlement's wall (`SETTLEMENT_EXPANSION_LEVEL_WALL_HEX_INFO`): its hex, its wall's edges (a bit a game direction,
/// `game_neighbour`) and the edges found outside the wall.
#[derive(Clone, Copy, Debug, PartialEq)]
struct WallEntry {
    cell: (u16, u16),
    edges: u32,
    outside: u32,
}

/// A settlement's wall as a new campaign traces it (`SETTLEMENT_EXPANSION_INFO::setup_wall`): one outer contour around `walls` (the
/// union of the active slots' `SLOT_WALL_ARRAY` hexes, in slot then array order). It starts at the first hex of the greatest column,
/// looking south (bit 8), the start's outside edges 4 (south-east). From each hex it looks clockwise: a neighbour that is not a wall
/// hex adds its edge to the hex's outside edges; a wall hex is stepped onto, the next look starting a sixth clockwise of the way back.
/// A hex stepped onto that is in the settlement's sprawl map (`in_map`) is recorded: the previous entry gains the edge stepped
/// through and its outside edges, the new one the edge back. It ends looking south-east (bit 4) from the start; the last entry is
/// then joined to the first and takes the start's outside edges. A hex can be recorded more than once.
fn wall_trace(walls: &[(u16, u16)], in_map: &dyn Fn((u16, u16)) -> bool) -> Vec<WallEntry> {
    let set: std::collections::HashSet<(u16, u16)> = walls.iter().copied().collect();
    let start = walls.iter().fold((0u16, 0u16), |s, &h| if h.0 > s.0 { h } else { s });
    let mut entries: Vec<WallEntry> = vec![];
    let (mut cur, mut d, mut start_outside, mut outside) = (start, 8u32, 4u32, 0u32);
    // The trace of a closed contour visits each hex a few times at most; the bound only guards against a malformed array.
    for _ in 0..(walls.len() + 1) * 64 {
        if d == 4 && cur == start {
            break;
        }
        let next = game_neighbour(cur, d.trailing_zeros()).filter(|n| set.contains(n));
        let Some(n) = next else {
            if cur == start {
                start_outside |= d;
            } else {
                outside |= d;
            }
            d = if d == 0x20 { 1 } else { d * 2 };
            continue;
        };
        let back = if d < 5 { d * 8 } else { d >> 3 };
        if in_map(n) {
            if let Some(last) = entries.last_mut() {
                last.edges |= d;
                last.outside |= outside;
                outside = 0;
            }
            entries.push(WallEntry { cell: n, edges: back, outside: 0 });
        }
        cur = n;
        d = if back == 0x20 { 1 } else { back * 2 };
    }

    if let (Some(first), Some(last)) = (entries.first().map(|e| e.cell), entries.last_mut()) {
        last.edges |= (0..6).find(|&i| game_neighbour(last.cell, i) == Some(first)).map_or(0, |i| 1 << i);
        last.outside |= start_outside;
    }
    entries
}

/// A wall's hexes with their edges and outside edges as `SETTLEMENT_EXPANSION_MANAGER::update_wall_info` sets them: per entry in order,
/// the last entry of a hex replacing the earlier ones (`set_wall_info`); the hexes in their first entry's order.
fn wall_hexes(entries: &[WallEntry]) -> Vec<WallEntry> {
    let mut out: Vec<WallEntry> = vec![];
    for e in entries {
        match out.iter_mut().find(|o| o.cell == e.cell) {
            Some(o) => *o = *e,
            None => out.push(*e),
        }
    }
    out
}

/// A startpos slot of a settlement's expansion map (`SLOT_MAP_DATA`): its index (0 the main slot, 1 the port, then the secondary
/// ones), whether its cell is set, its zone's mask (the record's last number: the slots its zone touches, a bit an index; Mediolanum's
/// main slot 12: slots 2 and 3) and its wall hexes.
struct ExpansionSlot {
    index: usize,
    set: bool,
    mask: u32,
    walk: Vec<(u16, u16)>,
}

/// Every slot of a settlement's expansion map, the main slot and the port first.
fn expansion_slots(data: &RecordNode) -> Vec<ExpansionSlot> {
    let records = data.children().iter().flatten().filter_map(as_record);
    let primary = records.clone().filter(|r| r.name() == "SLOT_MAP_DATA");
    let secondary = records
        .filter(|r| r.name() == "SECONDARY_SLOT_ARRAY")
        .flat_map(|a| a.children().iter().flatten().filter_map(as_record))
        .filter(|r| r.name() == "SLOT_MAP_DATA");
    primary
        .chain(secondary)
        .filter_map(|slot| {
            let g = slot.children().first()?;
            let nums: Vec<u32> = g.iter().filter(|n| as_record(n).is_none()).filter_map(u32_of).collect();
            let walk = wall_walks_of(slot);
            Some(ExpansionSlot {
                index: *nums.first()? as usize,
                set: nums.get(1).is_some_and(|&c| c != 65535),
                mask: nums.last().copied().unwrap_or(0),
                walk,
            })
        })
        .collect()
}

/// A slot's wall hexes (`SLOT_WALL_ARRAY`, in order).
fn wall_walks_of(slot: &RecordNode) -> Vec<(u16, u16)> {
    let Some(walls) = child(slot, "SLOT_WALL_ARRAY") else { return vec![] };
    walls
        .children()
        .iter()
        .filter_map(|g| {
            let mut v = g.iter().filter_map(|n| match n {
                NodeType::U16(x) => Some(*x),
                _ => None,
            });
            Some((v.next()?, v.next()?))
        })
        .collect()
}

/// The order a new campaign links a settlement's secondary slots in (fn 0x10a7cda0, 0x10a57e60; docs/re/terry.md, "Settlements at
/// the start"): from the main slot and the port, each step one of the slots the linked ones' zone masks name (not the main slot or
/// the port, not linked yet), `steps` of them (the region's secondary slots with a building). The game draws the step's slot from the
/// campaign's shared random state, not reproducible (two new campaigns of one start differ): DEVIATION, the same draw on a seed of the
/// region's key and the step. RenderDoc, capture A's 42 settlements and four other captures': the game's linked slots are as many as
/// their secondary buildings (34 of 42 alike, the others far off, undrawn), which ones as likely as by chance: the lowest-index
/// candidate, the highest or this draw each match 30 - 50 % of them.
fn expansion_order(slots: &[ExpansionSlot], steps: usize, region: &str) -> Vec<usize> {
    let mut linked: std::collections::BTreeSet<usize> = slots.iter().filter(|s| s.index < 2 && s.set).map(|s| s.index).collect();
    let mut order = vec![];
    for step in 0..steps {
        let mask = slots.iter().filter(|s| linked.contains(&s.index)).fold(0u32, |m, s| m | s.mask);
        let mut candidates: Vec<usize> = slots
            .iter()
            .filter(|s| s.set && s.index >= 2 && s.index < 32 && mask & (1 << s.index) != 0 && !linked.contains(&s.index))
            .map(|s| s.index)
            .collect();
        candidates.sort_unstable();
        candidates.dedup();
        if candidates.is_empty() {
            break;
        }
        let seed =
            region.bytes().chain((step as u32).to_le_bytes()).fold(0x811c_9dc5u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
        let x = seed.wrapping_mul(0x343fd).wrapping_add(0x0026_9ec3);
        let pick = candidates[(((x >> 16) & 0xffff) as usize * candidates.len()) >> 16];
        linked.insert(pick);
        order.push(pick);
    }
    order
}

/// A sprawl cell's level at the start (fns 0x10a56c50, 0x10a56d10, 0x10a1bd60; docs/re/terry.md, "Settlements at the start"): each
/// step after the first levels the zones of the slots linked so far, before it links its own; in a capital (fn 0x10a60880,
/// `has_walls`: a province's capital, [`DisplayTables::is_capital`]) a cell whose slot is linked draws `1 + [r < 0.75] + [r' < 0.1]`
/// and keeps the highest, so a zone draws once a later step: the main slot's and the port's every step, the last slot linked's never (level 1). RenderDoc, capture A:
/// Rome, Mediolanum, Lugdunum, Ravenna and Londinium, one zone at level 1 in each (the last linked), the others' cells at 2 and 3.
/// The draws are the campaign's shared random state's: DEVIATION, the same draws on a seed of the region's key, the cell and the step.
/// `linked_at`: the step the cell's slot was linked at (0 the main slot and the port); `steps`: the secondary slots linked.
fn sprawl_level(region: &str, cell: (u16, u16), linked_at: usize, steps: usize, capital: bool) -> u32 {
    if !capital {
        return 1;
    }
    let mut level = 1;
    for step in linked_at + 1..=steps {
        let seed = region
            .bytes()
            .chain(u32::from(cell.0).to_le_bytes())
            .chain(u32::from(cell.1).to_le_bytes())
            .chain((step as u32).to_le_bytes())
            .fold(0x811c_9dc5u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
        let a = seed.wrapping_mul(0x343fd).wrapping_add(0x0026_9ec3);
        let b = a.wrapping_mul(0x343fd).wrapping_add(0x0026_9ec3);
        let r = |x: u32| ((x >> 16) & 0xffff) as f32 / 65535.0;
        level = level.max(1 + u32::from(r(a) < 0.75) + u32::from(r(b) < 0.1));
    }
    level
}

/// A settlement's slot cells in the startpos (`SETTLEMENT/SETTLEMENT_EXPANSION_MANAGER/SETTLEMENT_EXPANSION_MAP_DATA`: its
/// `SLOT_MAP_DATA`, the main slot and the port, and its `SECONDARY_SLOT_ARRAY`'s): the slot's index (the leading u32) -> its cell.
pub(crate) fn startpos_slot_cells(settlement: &RecordNode) -> HashMap<usize, (u16, u16)> {
    let mut out = HashMap::new();
    let Some(data) = child(settlement, "SETTLEMENT_EXPANSION_MANAGER").and_then(|m| child(m, "SETTLEMENT_EXPANSION_MAP_DATA")) else {
        return out;
    };
    let mut take = |r: &RecordNode| {
        for g in r.children() {
            let mut v = g.iter().filter(|n| as_record(n).is_none());
            let (Some(i), Some(NodeType::U16(c)), Some(NodeType::U16(row))) = (v.next().and_then(u32_of), v.next(), v.next()) else {
                continue;
            };
            out.insert(i as usize, (*c, *row));
        }
    };

    for r in data.children().iter().flatten().filter_map(as_record) {
        match r.name().as_str() {
            "SLOT_MAP_DATA" => take(r),
            "SECONDARY_SLOT_ARRAY" => {
                r.children().iter().flatten().filter_map(as_record).filter(|s| s.name() == "SLOT_MAP_DATA").for_each(&mut take)
            }
            _ => {}
        }
    }

    out
}

/// A db table's rows by column name (every file of `db/<table>/`; `read` gives a path's bytes, `list` the paths under a prefix).
pub fn table_rows(
    schema: &Schema,
    table: &str,
    list: &dyn Fn(&str) -> Vec<String>,
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Vec<HashMap<String, String>> {
    let mut out = vec![];
    for path in list(&format!("db/{table}/")) {
        let Some(bytes) = read(&path) else { continue };
        let mut extra = DecodeableExtraData::default();
        extra.set_schema(Some(schema));
        extra.set_table_name(Some(table));
        let Ok(db) = DB::decode(&mut Cursor::new(&bytes), &Some(extra)) else { continue };
        let names: Vec<String> = db.definition().fields_processed().iter().map(|f| f.name().to_owned()).collect();
        for row in db.data().iter() {
            out.push(names.iter().cloned().zip(row.iter().map(|c| c.data_to_string().into_owned())).collect());
        }
    }

    out
}

/// The tables the models are chosen with.
#[derive(Clone, Debug, Default)]
pub struct DisplayTables {
    /// faction -> subculture; subculture -> culture.
    pub subculture: HashMap<String, String>,
    pub culture: HashMap<String, String>,

    /// building level -> (faction, subculture, culture, model id) rows.
    pub ids: HashMap<String, Vec<[String; 4]>>,

    /// (sprawl piece type, level) -> (faction, subculture, culture, model id) rows (the same table's `sprawl_piece_type` rows without a
    /// building level: a row with one is the level's, its sprawl piece ignored, `SETTLEMENT_BUILDING_SET::add_building`).
    pub sprawl: HashMap<(String, u32), Vec<[String; 4]>>,

    /// The building sets (`CAMPAIGN_SETTLEMENT_DISPLAY_RESOURCES::init`): a row is its faction's set's, else its subculture's, else its
    /// culture's, else the default set's; the factions, subcultures and cultures with a set (any row of theirs).
    pub faction_sets: std::collections::HashSet<String>,
    pub subculture_sets: std::collections::HashSet<String>,
    pub culture_sets: std::collections::HashSet<String>,

    /// The rebel factions (`factions.is_rebel`): their settlements take the default set.
    pub rebels: std::collections::HashSet<String>,

    /// model id -> model path by the row's `state` ([`ModelState`]): normal (a row without one, else of another state than these),
    /// `building_state_abandoned` and `building_state_abandoned_since_start` (Attila's ruins at the start drawn as wilderness,
    /// `ruins/wilderness_slot1` against the normal `ruined_slot_1` and the abandoned `ruined_slot_1`).
    pub models: HashMap<String, String>,
    pub abandoned: HashMap<String, String>,
    pub since_start: HashMap<String, String>,

    /// The model ids of the sprawl rows keyed as an abandoned settlement's (Thrones' `wall_14_abandoned_generic_lvl_1`: ruins), left
    /// out of a lookup in the normal state (ASSUMPTION: by the key, where their rows have no state).
    pub abandoned_keyed: std::collections::HashSet<String>,

    /// The aqueducts by region (`campaign_settlement_display_aqueducts`), and the building levels with `has_aqueduct`.
    pub aqueducts: Vec<Aqueduct>,
    pub with_aqueduct: std::collections::HashSet<String>,

    /// The building levels of a major settlement by the table (`building_levels.building_instance_key` `..._Settlement_Major`: Rome 2's
    /// `<culture>_city_<n>` chains, `rom_Settlement_Major`, against its towns' and resource settlements' `rom_SettlementMinor`; Attila's
    /// and Thrones' have none, their names say it: `is_major`).
    pub majors: std::collections::HashSet<String>,

    /// The provinces' capitals (`region_to_province_junctions`' `is_capital`): the settlements the game walls and levels the sprawl of
    /// (`SETTLEMENT_EXPANSION_MANAGER::has_walls`: the region is its province's `m_capital`).
    pub capitals: std::collections::HashSet<String>,
}

/// A display model's state (`BUILDING_MODEL_STATE`, the display rows' `state`), as far as the editor tells them apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelState {
    Normal,
    Abandoned,
    SinceStart,
}

impl ModelState {
    /// The states a lookup asks for in turn (`SETTLEMENT_BUILDING_SET::get_model`, `get_wall_model`, `get_tower_model`,
    /// `CAMPAIGN_SETTLEMENT_DISPLAY_RESOURCES::get_model`): `abandoned_since_start` first in a settlement whose main slot is abandoned
    /// and never changed its building (`since_start`), then a wall's or tower's on an abandoned hex `abandoned` (`ruined`), others
    /// the normal state.
    #[must_use]
    pub fn lookup(since_start: bool, ruined: bool) -> &'static [ModelState] {
        match (since_start, ruined) {
            (true, true) => &[ModelState::SinceStart, ModelState::Abandoned],
            (true, false) => &[ModelState::SinceStart, ModelState::Normal],
            (false, true) => &[ModelState::Abandoned],
            (false, false) => &[ModelState::Normal],
        }
    }
}

impl DisplayTables {
    /// The tables of the game's packs.
    pub fn read(schema: &Schema, list: &dyn Fn(&str) -> Vec<String>, read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Self {
        let rows = |t: &str| table_rows(schema, t, list, read);
        let get = |r: &HashMap<String, String>, k: &str| r.get(k).cloned().unwrap_or_default();
        let mut t = Self::default();
        for r in rows("factions_tables") {
            t.subculture.insert(get(&r, "key"), get(&r, "subculture"));
            if get(&r, "is_rebel") == "true" {
                t.rebels.insert(get(&r, "key"));
            }
        }

        for r in rows("cultures_subcultures_tables") {
            t.culture.insert(get(&r, "subculture"), get(&r, "culture"));
        }

        for r in rows("campaign_settlement_display_building_ids_tables") {
            let level = get(&r, "building_level_key");
            // Attila's row names its model id; Rome 2's row key is its model id (`display_building_key` of the next table).
            let model = Some(get(&r, "building_model_id")).filter(|m| !m.is_empty()).unwrap_or_else(|| get(&r, "key"));
            let row = [get(&r, "faction"), get(&r, "sub_culture"), get(&r, "culture"), model];
            match (row[0].is_empty(), row[1].is_empty(), row[2].is_empty()) {
                (false, _, _) => t.faction_sets.insert(row[0].clone()),
                (true, false, _) => t.subculture_sets.insert(row[1].clone()),
                (true, true, false) => t.culture_sets.insert(row[2].clone()),
                _ => false,
            };
            let piece = get(&r, "sprawl_piece_type");
            if !level.is_empty() {
                // Keyed by the level alone (Rome 2's `3c_rome_city_aurelian_walls_5` rows of `aurelian_sprawl_*` and Attila's 8 ruins
                // rows are that building's model, not sprawl).
                t.ids.entry(level).or_default().push(row);
            } else if !piece.is_empty() {
                // An abandoned settlement's pieces (Thrones' `wall_14_abandoned_generic_lvl_1`: ruins) are another model state's, not a
                // held one's (`abandoned_keyed`); the abandoned pieces themselves (`sprawl_abandoned_hex`, `abandoned_slot`) are not.
                if !piece.contains("abandoned") && get(&r, "key").contains("abandoned") {
                    t.abandoned_keyed.insert(row[3].clone());
                }
                t.sprawl.entry((piece, get(&r, "sprawl_piece_level").parse().unwrap_or(0))).or_default().push(row);
            }
        }

        // The normal state's rows first (an id's rows of the other states came first in some tables: `ruined_slot_1` is
        // `abandoned_slot_generic`'s normal model and its `building_state_abandoned` one).
        let buildings = rows("campaign_settlement_display_buildings_tables");
        for normal in [true, false] {
            for r in &buildings {
                let flagged = ["is_slum", "is_sieged", "is_blockaded"].iter().any(|k| get(r, k) == "true");
                let path = get(r, "building_path").replace('\\', "/").to_lowercase();
                let id = Some(get(r, "model_id")).filter(|m| !m.is_empty()).unwrap_or_else(|| get(r, "display_building_key"));
                let state = get(r, "state");
                if flagged || path.is_empty() || state.is_empty() != normal {
                    continue;
                }
                let map = match state.as_str() {
                    "building_state_abandoned_since_start" => &mut t.since_start,
                    "building_state_abandoned" => &mut t.abandoned,
                    _ => &mut t.models,
                };
                map.entry(id).or_insert(path);
            }
        }

        let num = |r: &HashMap<String, String>, k: &str| r.get(k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
        for r in rows("campaign_settlement_display_aqueducts_tables") {
            t.aqueducts.push(Aqueduct {
                region: get(&r, "region_key"),
                model: get(&r, "building_path").replace('\\', "/").to_lowercase(),
                world: (num(&r, "position_x_map"), num(&r, "position_y_map")),
                height: num(&r, "position_z_height"),
                rotation: num(&r, "rotation_cw_radians"),
            });
        }

        let levels = rows("building_levels_tables");
        t.with_aqueduct = levels.iter().filter(|r| get(r, "has_aqueduct") == "true").map(|r| get(r, "level_name")).collect();
        t.capitals = rows("region_to_province_junctions_tables")
            .iter()
            .filter(|r| get(r, "is_capital") == "true")
            .map(|r| get(r, "region"))
            .collect();
        t.majors = levels
            .iter()
            .filter(|r| get(r, "building_instance_key").to_lowercase().ends_with("settlement_major"))
            .map(|r| get(r, "level_name"))
            .collect();
        t
    }

    /// A main slot's building of a major settlement: by its name (`is_major`) or by the table (`majors`; Rome 2's).
    pub fn is_major(&self, building: &str) -> bool {
        is_major(building) || self.majors.contains(building)
    }

    /// Whether a region's settlement is walled and its sprawl levelled as a capital's: the region is its province's capital
    /// ([`Self::capitals`]); without the db's provinces (none read), its main slot's building is a major settlement's (`is_major`).
    pub fn is_capital(&self, region: &str, main_building: Option<&str>) -> bool {
        if self.capitals.is_empty() { main_building.is_some_and(|b| self.is_major(b)) } else { self.capitals.contains(region) }
    }

    /// The model of a sprawl piece (a wall, a tower...) at a level in the building set of `faction` ([`Self::pick`]).
    pub fn sprawl_model(&self, piece: &str, level: u32, faction: &str) -> Option<&str> {
        self.pick(self.sprawl.get(&(piece.to_owned(), level))?, faction)
    }

    /// The model of a building level in the building set of `faction` ([`Self::pick`]).
    pub fn model(&self, building: &str, faction: &str) -> Option<&str> {
        self.pick(self.ids.get(building)?, faction)
    }

    /// [`Self::sprawl_model`] and [`Self::model`] in the first of `states` the set has a model in ([`ModelState::lookup`]).
    pub fn sprawl_model_in(&self, piece: &str, level: u32, faction: &str, states: &[ModelState]) -> Option<&str> {
        self.pick_in(self.sprawl.get(&(piece.to_owned(), level))?, faction, states)
    }

    pub fn model_in(&self, building: &str, faction: &str, states: &[ModelState]) -> Option<&str> {
        self.pick_in(self.ids.get(building)?, faction, states)
    }

    /// The model of a lookup's rows in a faction's building set (`CAMPAIGN_SETTLEMENT_DISPLAY_RESOURCES::find_building_set`): ONE set,
    /// the faction's if it has any row, else its subculture's, else its culture's, else the default set; a rebel faction or none (empty)
    /// the default set. A lookup the set has no model for falls back to the default set only (`draw_walls`' second `get_wall_model`).
    /// Of the set's rows the first with a model (DEVIATION: the game picks the hex's `m_variation_id` modulo the lookup's models, a
    /// draw of the campaign's start).
    fn pick(&self, rows: &[[String; 4]], faction: &str) -> Option<&str> {
        self.pick_in(rows, faction, &[ModelState::Normal])
    }

    /// [`Self::pick`] in the first of `states` the set has a model in (`find_model_from_lookup` asked in turn), then the same in the
    /// default set.
    fn pick_in(&self, rows: &[[String; 4]], faction: &str, states: &[ModelState]) -> Option<&str> {
        let sub = self.subculture.get(faction).map_or("", String::as_str);
        let cult = self.culture.get(sub).map_or("", String::as_str);
        // The set as the key column its rows fill (0 faction, 1 subculture, 2 culture, 3 default) and the key.
        let set: (usize, &str) = if faction.is_empty() || self.rebels.contains(faction) {
            (3, "")
        } else if self.faction_sets.contains(faction) {
            (0, faction)
        } else if !sub.is_empty() && self.subculture_sets.contains(sub) {
            (1, sub)
        } else if !cult.is_empty() && self.culture_sets.contains(cult) {
            (2, cult)
        } else {
            (3, "")
        };
        let in_set = |r: &[String; 4], (col, key): (usize, &str)| (0..col).all(|i| r[i].is_empty()) && (col == 3 || r[col] == key);
        let find = |set: (usize, &str)| {
            states.iter().find_map(|state| {
                let (models, normal) = match state {
                    ModelState::Normal => (&self.models, true),
                    ModelState::Abandoned => (&self.abandoned, false),
                    ModelState::SinceStart => (&self.since_start, false),
                };
                rows.iter()
                    .filter(|r| in_set(r, set) && !(normal && self.abandoned_keyed.contains(&r[3])))
                    .find_map(|r| models.get(&r[3]).map(String::as_str))
            })
        };
        find(set).or_else(|| if set.0 == 3 { None } else { find((3, "")) })
    }
}

/// The campaign world's bounds in a map's `map_data.esf`: `REGIONS_DATA`'s two `Coord2d`, min x, min y, max x, max y (0, 0, 678.5,
/// 556.14 on Attila's `main_attila_map` and TDD's `rom_third_age_map`). The game scales the campaign's terrain to the world's width
/// (empire.retail.dll fn 0x10ad9b40 passes it to the terrain's loader, fn 0x11806d80: a cell `width / the map's cells across`, the
/// same scale along z), so a world unit of the props' markers is `cells / width` cells; none when the file has no such pair.
#[must_use]
pub fn world_bounds(map_data: &[u8]) -> Option<[f64; 4]> {
    let md = ESF::decode(&mut Cursor::new(map_data), &None).ok()?;
    let root = as_record(md.root_node())?;
    let regions_data = child(root, "REGIONS_DATA")?;
    let corners: Vec<(f64, f64)> = regions_data.children().iter().find_map(|g| {
        let v: Vec<(f64, f64)> = g
            .iter()
            .filter_map(|n| match n {
                NodeType::Coord2d(c) => Some((f64::from(*c.x()), f64::from(*c.y()))),
                _ => None,
            })
            .collect();
        (v.len() >= 2).then_some(v)
    })?;
    let ([x0, y0], [x1, y1]) = ([corners[0].0, corners[0].1], [corners[1].0, corners[1].1]);
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1, y1])
}

/// The provinces' capitals of a startpos (`CAMPAIGN_ENV/CAMPAIGN_MODEL/CAMPAIGN_MAP_DATA/PROVINCES_DATA/PROVINCE_DATA_ARRAY`: each
/// `PROVINCE_DATA`'s texts the province's key, then its capital region's key, then its regions in a `PROVINCE_DATA_ARRAY`; Attila's main
/// campaign: 62); empty when the startpos has none.
pub fn province_capitals(startpos_root: &RecordNode) -> std::collections::HashSet<String> {
    ["CAMPAIGN_ENV", "CAMPAIGN_MODEL", "CAMPAIGN_MAP_DATA", "PROVINCES_DATA", "PROVINCE_DATA_ARRAY"]
        .iter()
        .try_fold(startpos_root, |r, n| child(r, n))
        .into_iter()
        .flat_map(|a| a.children().iter().flatten().filter_map(as_record))
        .filter(|r| r.name() == "PROVINCE_DATA")
        .filter_map(|r| r.children().first()?.iter().filter(|n| as_record(n).is_none()).filter_map(str_of).nth(1).map(str::to_owned))
        .filter(|k| !k.is_empty())
        .collect()
}

/// The settlements of a campaign from its map's `map_data.esf`, its startpos and the display tables. A settlement is walled and its
/// sprawl levelled as a capital's when its region is its province's capital (`SETTLEMENT_EXPANSION_MANAGER::has_walls`): the
/// startpos's provinces ([`province_capitals`]), else [`DisplayTables::is_capital`].
///
/// # Errors
///
/// A file is not an ESF, or the map data has no world.
pub fn read(map_data: &[u8], startpos: &[u8], tables: &DisplayTables) -> Result<Cities, String> {
    let md = ESF::decode(&mut Cursor::new(map_data), &None).map_err(|e| format!("map_data.esf: {e}"))?;
    let sp = ESF::decode(&mut Cursor::new(startpos), &None).map_err(|e| format!("startpos.esf: {e}"))?;
    let md_root = as_record(md.root_node()).ok_or("map_data.esf: no root record")?;
    let regions_data = child(md_root, "REGIONS_DATA").ok_or("map_data.esf: no REGIONS_DATA")?;
    let world = regions_data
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
    let grid = child(regions_data, "theatres")
        .and_then(|t| child(t, "CAMPAIGN_THEATRE"))
        .and_then(|t| child(t, "HEX_MAP_DATA"))
        .and_then(|h| h.children().first().map(|g| g.iter().filter_map(u32_of).take(2).collect::<Vec<_>>()))
        .filter(|v| v.len() == 2)
        .map(|v| (v[0], v[1]))
        .ok_or("map_data.esf: no hex grid")?;

    // RPFM's MapScale: world units a raw unit, across and down.
    let raw_w = f64::from(grid.0.saturating_sub(1)) * CELL_RAW_WIDTH;
    let raw_h = f64::from(grid.1) * CELL_RAW_HEIGHT + CELL_RAW_HEIGHT / 2.0;
    let (sx, sy) = (world.0 / raw_w, world.1 / raw_h);
    // A cell's centre: RPFM's `world_position` (raw = world / scale + 4, a hex 8 raw units across: its centre is the raw origin of its
    // column and row, 4 in, so the world position of column * 6 and row * 8 raw units, odd columns half a row up).
    let centre = |(c, r): (u16, u16)| {
        let x = f64::from(c) * CELL_RAW_WIDTH * sx;
        let y = f64::from(r) * CELL_RAW_HEIGHT * sy + if c % 2 == 1 { CELL_RAW_HEIGHT / 2.0 * sy } else { 0.0 };
        (x, y)
    };

    // The map's slots by region: main, port (or none), the secondary ones.
    let mut map_slots: HashMap<String, Vec<Option<(u16, u16)>>> = HashMap::new();
    if let Some(block) = child(regions_data, "REGIONS_BLOCK") {
        for region in block.children().iter().flatten().filter_map(as_record).filter(|r| r.name() == "REGION_DATA") {
            let Some(key) = region.children().first().and_then(|g| g.iter().find_map(str_of)) else { continue };
            let Some(info) = child(region, "SETTLEMENT_INFO") else { continue };
            // A group of the slot array a slot (RPFM's `map_slot`): its first position.
            let slots: Vec<(u16, u16)> = child(info, "SLOT_ARRAY_BLOCK")
                .into_iter()
                .flat_map(|b| b.children().iter())
                .filter_map(|g| g.iter().filter_map(as_record).find(|r| r.name() == "SLOT_POSITIONS_BLOCK").and_then(first_cell))
                .collect();
            let port = child(info, "PORT_POSITIONS_BLOCK").and_then(first_cell);
            let mut v = vec![slots.first().copied(), port];
            v.extend(slots.iter().skip(1).map(|&c| Some(c)));
            map_slots.insert(key.to_owned(), v);
        }
    }

    // The startpos's factions and regions.
    let sp_root = as_record(sp.root_node()).ok_or("startpos.esf: no root record")?;
    let capitals = province_capitals(sp_root);
    let world_rec =
        ["CAMPAIGN_ENV", "CAMPAIGN_MODEL", "WORLD"].iter().try_fold(sp_root, |r, n| child(r, n)).ok_or("startpos.esf: no WORLD")?;
    let mut factions: HashMap<u32, String> = HashMap::new();
    if let Some(array) = child(world_rec, "FACTION_ARRAY") {
        for f in array.children().iter().flatten().filter_map(as_record).filter(|r| r.name() == "FACTION") {
            for g in f.children() {
                if let (Some(id), Some(key)) = (leaf(g, None, 1).and_then(u32_of), faction_key(g)) {
                    factions.insert(id, key.to_owned());
                }
            }
        }
    }

    // The settlement models' scale: their ground decal (`ProjectedDecalV2`, 5.51 x 5.72 model units on every settlement and port model
    // measured) is the slot's footprint, the anchor cell and its six neighbours, of hexes 1.1 model units a side; the map's hexes are
    // regular in world units (6 * sx = 1.5 sides, 8 * sy = sqrt(3) sides: `main_attila_map` 0.4457 a side), so a model unit is
    // 0.4457 / 1.1 = 0.405 world units.
    let model_scale = CELL_RAW_WIDTH * sx / 1.5 / 1.1;
    let mut cities = Cities { world, grid, model_scale, ..Default::default() };
    let (mut no_cell, mut no_model, mut no_building) = (0, 0, 0);
    let (mut from_startpos, mut agree, mut differ) = (0, 0, 0);
    let mut unmatched: HashMap<String, usize> = HashMap::new();
    let mut aqueduct_regions = std::collections::HashSet::new();
    let regions = child(world_rec, "REGION_MANAGER").and_then(|m| child(m, "REGIONS_ARRAY")).ok_or("startpos.esf: no REGIONS_ARRAY")?;
    for region in regions.children().iter().flatten().filter_map(as_record).filter(|r| r.name() == "REGION") {
        for g in region.children() {
            let Some(key) = leaf(g, None, 2).and_then(str_of) else { continue };
            let owner = leaf(g, Some("SETTLEMENT"), 9).and_then(u32_of).and_then(|id| factions.get(&id)).cloned().unwrap_or_default();
            if !owner.is_empty() {
                cities.owners.insert(key.to_owned(), owner.clone());
            }
            let Some(manager) = g.iter().filter_map(as_record).find(|r| r.name() == "REGION_SLOT_MANAGER") else { continue };
            let cells = map_slots.get(key);
            let own_cells = g.iter().filter_map(as_record).find(|r| r.name() == "SETTLEMENT").map(startpos_slot_cells).unwrap_or_default();
            let slots: Vec<&RecordNode> = child(manager, "REGION_SLOT_ARRAY")
                .into_iter()
                .flat_map(|a| a.children().iter().flatten().filter_map(as_record))
                .filter(|r| r.name() == "REGION_SLOT")
                .collect();
            let expansion = g
                .iter()
                .filter_map(as_record)
                .find(|r| r.name() == "SETTLEMENT")
                .and_then(|s| child(s, "SETTLEMENT_EXPANSION_MANAGER"))
                .and_then(|m| child(m, "SETTLEMENT_EXPANSION_MAP_DATA"));
            // The slots a new campaign links (`expansion_order`): the main slot and the port, then one a secondary slot with a building,
            // in the region's order; its j-th secondary building stands at the j-th linked slot (fn 0x10a56c50, 0x10a420a0), not at its
            // own index. The wall rings the main slot, the port and every linked one: each secondary slot with a building, in the
            // region's order, empty ones passed over, moves the wall out a step
            // (`SETTLEMENT_EXPANSION_MANAGER::expand_into_active_secondary_slots`; ASSUMPTION: its expansion area always fits, the
            // step's `expand_into_area` not modelled).
            let exp_slots = expansion.map(expansion_slots).unwrap_or_default();
            let kinds: Vec<(String, Option<String>, Option<String>)> = slots.iter().map(|s| slot_of(s)).collect();
            let secondary_kind = |k: &str| k != "primary" && k != "port";
            let built = kinds.iter().filter(|(k, b, _)| secondary_kind(k) && b.is_some()).count();
            let walled_steps = built;
            let order = expansion_order(&exp_slots, built, key);
            let first: std::collections::HashSet<usize> = exp_slots.iter().filter(|s| s.index < 2 && s.set).map(|s| s.index).collect();
            let linked: std::collections::HashSet<usize> = first.iter().copied().chain(order.iter().copied()).collect();
            // The settlement's building set (`CAMPAIGN_SETTLEMENT_DISPLAY::update`, its sprawl and walls): the faction that built it
            // (`SETTLEMENT::settlement_built_by_faction`: its main slot's building's creator, else the owner).
            let built_by = kinds
                .iter()
                .find(|(k, _, _)| k == "primary")
                .and_then(|(_, b, c)| b.as_ref().and(c.clone()))
                .unwrap_or_else(|| owner.clone());
            // Abandoned slots (`slot_abandoned`); the settlement's sprawl is abandoned with its main slot (`abandoned_state_changed`
            // at a new campaign: a town's hexes take its main slot's state; a capital's, its walls' step back to none, all of them),
            // and drawn in the state `abandoned_since_start` while that slot never changed its building.
            let abandoned_slots: Vec<(bool, bool)> = slots.iter().map(|s| slot_abandoned(s)).collect();
            let main_state = kinds.iter().position(|(k, _, _)| k == "primary").map_or((false, false), |i| abandoned_slots[i]);
            let (abandoned, since_start) = (main_state.0, main_state.0 && !main_state.1);
            let mut placed_secondary = 0;
            for (index, slot) in slots.iter().enumerate() {
                let (kind, building, faction) = slot_of(slot);
                if building.as_ref().is_some_and(|b| tables.with_aqueduct.contains(b)) {
                    aqueduct_regions.insert(key.to_owned());
                }

                // The map's cell of the slot by its kind (the main slot, the port, the secondary ones in order: a region without a port has
                // no port slot, its secondary ones start at index 1), else the startpos's own (its settlement's expansion data; 65535 unset).
                let map_index = match kind.as_str() {
                    "primary" => Some(0),
                    "port" => Some(1),
                    _ if building.is_some() => {
                        placed_secondary += 1;
                        order.get(placed_secondary - 1).copied()
                    }
                    _ => None,
                };
                let map_cell = map_index.and_then(|i| cells.and_then(|c| c.get(i).copied().flatten()));
                let own = map_index.and_then(|i| own_cells.get(&i)).copied().filter(|&(c, r)| c != u16::MAX && r != u16::MAX);
                match (map_cell, own) {
                    (Some(a), Some(b)) if a == b => agree += 1,
                    (Some(_), Some(_)) => differ += 1,
                    (None, Some(_)) => from_startpos += 1,
                    _ => {}
                }

                let Some(cell) = map_cell.or(own) else {
                    no_cell += usize::from(building.is_some());
                    continue;
                };

                // The building's set (`CAMPAIGN_SETTLEMENT_DISPLAY::update_slots`): its creator's (`BUILDING_BASE::faction_creator`;
                // without one, the owner's). An abandoned slot's building draws the set's `abandoned_slot` piece instead
                // (`CAMPAIGN_SETTLEMENT_DISPLAY_RESOURCES::get_model`).
                let set = faction.as_deref().unwrap_or(&owner);
                let model = building
                    .as_deref()
                    .and_then(|b| match abandoned_slots[index].0 {
                        true => tables.sprawl_model_in("abandoned_slot", 1, set, ModelState::lookup(since_start, false)),
                        false => tables.model_in(b, set, ModelState::lookup(since_start, false)),
                    })
                    .map(str::to_owned);
                match (&building, &model) {
                    (None, _) => no_building += 1,
                    (Some(b), None) => {
                        no_model += 1;
                        *unmatched.entry(b.clone()).or_default() += 1;
                    }
                    _ => {}
                }

                cities.slots.push(CitySlot { region: key.to_owned(), index, kind, cell, world: centre(cell), building, model, turn: 0 });
            }

            // The sprawl: the cells of the linked slots' zones (their bit in `zone_slots`: the startpos's slot index), not a footprint's,
            // the piece the cell's road or coast shape names, turned by its rotation, at its level (`sprawl_level`: in a capital 1 to 3
            // by the step its slot was linked at, else 1); the building's tier plays no part. Not drawn: the cells the game's path
            // search between the slots adds (fn 0x10a4cfe0, not decoded; capture A: none to four a settlement).
            let faction = built_by.clone();
            let main = kinds.iter().find(|(k, _, _)| k == "primary").and_then(|(_, b, _)| b.as_deref());
            let capital = if capitals.is_empty() { tables.is_capital(key, main) } else { capitals.contains(key) };
            // The settlement's sprawl map (`SETTLEMENT_EXPANSION_MANAGER::m_sprawl_map`): its sprawl hexes.
            let mut cell_info: HashMap<(u16, u16), CellInfo> = HashMap::new();
            if let Some(blocks) = expansion.and_then(|d| child(d, "SPRAWL_BLOCK")) {
                for sg in blocks.children() {
                    let Some(hex) = sg.iter().filter_map(as_record).find(|r| r.name() == "SPRAWL_HEX_MAP_DATA") else { continue };
                    let Some(hg) = hex.children().first() else { continue };
                    let v: Vec<i64> = hg
                        .iter()
                        .filter_map(|n| match n {
                            NodeType::Bool(b) => Some(i64::from(*b.value())),
                            NodeType::I32(x) => Some(i64::from(*x.value())),
                            other => u32_of(other).map(i64::from),
                        })
                        .collect();
                    // RPFM's writer: column, row, in a footprint, in a zone, the map's two edge masks, water, the road mask, its shape and
                    // rotation, the zones' slots, the coast mask, its shape and rotation.
                    let [
                        c,
                        r,
                        in_footprint,
                        in_zone,
                        road_edges,
                        river_edges,
                        water,
                        road_mask,
                        road_shape,
                        road_turn,
                        zone_slots,
                        sea_edges,
                        coast_shape,
                        coast_turn,
                    ] = v[..]
                    else {
                        continue;
                    };
                    cell_info.insert((c as u16, r as u16), CellInfo { road_edges, road_mask, water: water != 0, sea_edges });
                    cities.hexes.insert(
                        (c as u16, r as u16),
                        [in_footprint, in_zone, water, road_shape, road_turn, coast_shape, coast_turn, road_edges, river_edges, road_mask],
                    );
                    if in_zone == 0 || in_footprint != 0 {
                        continue;
                    }

                    if !(0..32).any(|k| zone_slots & (1 << k) != 0 && linked.contains(&(k as usize))) {
                        continue;
                    }
                    // The cell's slot (a sprawl hex is of one zone): the step it was linked at.
                    let linked_at = (0..32)
                        .find(|&k| zone_slots & (1 << k) != 0)
                        .and_then(|k| if first.contains(&k) { Some(0) } else { order.iter().position(|&o| o == k).map(|p| p + 1) })
                        .unwrap_or(0);
                    let level = sprawl_level(key, (c as u16, r as u16), linked_at, order.len(), capital);
                    let (piece, turn, level) = if water != 0 {
                        let shape = coast_shape as u32;
                        let piece = if [3, 7, 15, 31].contains(&shape) {
                            format!("sea_sprawl_edge_{}", shape_digits(shape))
                        } else {
                            "sea_sprawl_default".to_owned()
                        };
                        (piece, coast_turn as u32, level)
                    } else if abandoned {
                        // An abandoned settlement's land hexes: `sprawl_abandoned_hex` of level 1, whatever their roads
                        // (`SETTLEMENT_BUILDING_SET::get_model`; Attila's `ruins/wilderness01` .. `06` at the start).
                        ("sprawl_abandoned_hex".to_owned(), land_turn(key, usize::from(c as u16) << 16 | usize::from(r as u16)), 1)
                    } else {
                        // A hex without a road shape takes a turn the game draws when the campaign starts (fn 0x10a315f0: from its
                        // shared random state; not reproducible): DEVIATION, the same draw on a seed of the hex's own (`land_turn`).
                        let turn = if road_shape == 0 {
                            land_turn(key, usize::from(c as u16) << 16 | usize::from(r as u16))
                        } else {
                            road_turn as u32
                        };
                        (format!("sprawl_edge_{}", shape_digits(road_shape as u32)), turn, level)
                    };

                    let cell = (c as u16, r as u16);
                    let model = tables.sprawl_model_in(&piece, level, &faction, ModelState::lookup(since_start, false)).map(str::to_owned);
                    cities.sprawl.push(SprawlPiece { region: key.to_owned(), cell, world: centre(cell), piece, level, turn, model });
                }
            }

            // The slots' turns: a port's from the water around its anchor, the others' a draw (docs/re/terry.md, "Settlement models").
            let water = |cell: (u16, u16)| cities.hexes.get(&cell).is_some_and(|h| h[2] != 0);

            // A linked slot without a building (the main slot or the port: every secondary one linked holds one) draws the culture's
            // `empty_slot` piece (fn 0x10b29540 -> 0x10af68c0: `roman_slum`, the model `roman_farm_01`), on land only.
            let empty: Vec<usize> = cities
                .slots
                .iter()
                .enumerate()
                .filter(|(_, s)| s.region == key && s.building.is_none() && s.model.is_none() && !water(s.cell))
                .map(|(i, _)| i)
                .collect();
            for i in empty {
                // The set of the faction that built the settlement, else (a rebel) the owner's (`update_slots`).
                let by = if tables.rebels.contains(&built_by) { &owner } else { &built_by };
                cities.slots[i].model = tables.sprawl_model("empty_slot", 1, by).map(str::to_owned);
            }
            let turns: Vec<(usize, u32)> = cities
                .slots
                .iter()
                .enumerate()
                .filter(|(_, s)| s.region == key)
                .map(|(i, s)| (i, if s.kind == "port" { port_turn(s.cell, &water) } else { land_turn(&s.region, s.index) }))
                .collect();
            for (i, turn) in turns {
                cities.slots[i].turn = turn;
            }

            // The walls of a walled settlement (`SETTLEMENT_EXPANSION_MANAGER::has_walls`: a province's capital): one contour around
            // the wall hexes of its active slots, the main slot, the port and the linked ones in that order (`wall_trace`), each hex's
            // edges and outside edges its last entry's (`wall_hexes`).
            if capital {
                let active: Vec<&ExpansionSlot> = exp_slots
                    .iter()
                    .filter(|s| first.contains(&s.index))
                    .chain(order.iter().take(walled_steps).filter_map(|i| exp_slots.iter().find(|s| s.index == *i)))
                    .collect();
                let walls: Vec<(u16, u16)> = active.iter().flat_map(|s| s.walk.iter().copied()).collect();
                let hexes = wall_hexes(&wall_trace(&walls, &|c| cell_info.contains_key(&c)));
                let next_to_sea = |c: (u16, u16)| cell_info.get(&c).is_some_and(|i| i.sea_edges != 0);
                // Walls, gates and towers are of level 1 (`update_wall_info` sets the level 1; `generate_models_id`'s `%s_%d`); an
                // abandoned settlement's in the abandoned states (its hexes abandoned: Attila's ruined walls, its towers at the start
                // wilderness).
                let level = 1;
                let ruins = ModelState::lookup(since_start, abandoned);
                for h in &hexes {
                    // `CAMPAIGN_SETTLEMENT_DISPLAY::draw_walls`: one piece a hex, none on the sea, none without a wall edge to a hex of
                    // the sprawl map (`SETTLEMENT_EXPANSION_WALL_HEX_INFO::connection_infos`) or with all of them next to the sea.
                    let Some(info) = cell_info.get(&h.cell) else { continue };
                    let links: Vec<(u32, (u16, u16))> = (0..6)
                        .filter(|&i| h.edges & (1 << i) != 0)
                        .filter_map(|i| game_neighbour(h.cell, i).filter(|n| cell_info.contains_key(n)).map(|n| (i, n)))
                        .collect();
                    let at_sea = links.iter().filter(|(_, n)| next_to_sea(*n)).count();
                    if info.water || links.is_empty() || at_sea >= links.len() {
                        continue;
                    }

                    // The piece (`SETTLEMENT_BUILDING_SET::get_wall_model`): `wall_<type>`, `gatehouse_<type>` where the hex has road
                    // or river edges (a road's where it has road edges; `set_wall_info`, the game does not ask whether they cross the
                    // wall), `river_gatehouse_<type>` else; `_inverse` when the edge before its turn ((turn + 5) % 6) is not outside the
                    // wall, except a straight `1_4`, turned half a turn instead. Its model state the settlement's (`ruins`; ASSUMPTION:
                    // not damaged).
                    let (shape, rot) = connection_type(h.edges);
                    let kind = match (info.road_mask != 0 && shape != 0, info.road_edges != 0) {
                        (false, _) => "wall_",
                        (true, true) => "gatehouse_",
                        (true, false) => "river_gatehouse_",
                    };
                    let inverse = h.outside & (1 << ((rot + 5) % 6)) == 0;
                    let base = format!("{kind}{}", shape_digits(shape));
                    let (piece, turn) = match (inverse, shape) {
                        (true, 9) => (base, (rot + 3) % 6),
                        (true, _) => (format!("{base}_inverse"), rot),
                        _ => (base, rot),
                    };
                    let model = tables.sprawl_model_in(&piece, level, &faction, ruins).map(str::to_owned);
                    cities.sprawl.push(SprawlPiece {
                        region: key.to_owned(),
                        cell: h.cell,
                        world: centre(h.cell),
                        piece,
                        level,
                        turn,
                        model,
                    });

                    // Its towers, halfway to a linked hex (ASSUMPTION: on the ground there + 0.01 (`SprawlPiece::is_wall`); the game
                    // stands them at the mean of the two hexes' elevations + 0.01), turned by the edge (+ half a turn when the edge before it is not outside the wall): a
                    // connecting `tower` on each link north, north-east or south-east (each link drawn once, from one side); where some
                    // but not all links lead next to the sea, one `end_tower` (the last such link's) on those instead.
                    let mut end_tower = None;
                    for &(i, n) in &links {
                        let end = at_sea > 0 && next_to_sea(n);
                        if !end && i > 2 {
                            continue;
                        }
                        let turn = if h.outside & (1 << ((i + 5) % 6)) == 0 { (i + 3) % 6 } else { i };
                        let (a, b) = (centre(h.cell), centre(n));
                        let world = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
                        if end {
                            end_tower = Some((world, turn));
                            continue;
                        }
                        let model = tables.sprawl_model_in("tower", level, &faction, ruins).map(str::to_owned);
                        let piece = "tower".to_owned();
                        cities.sprawl.push(SprawlPiece { region: key.to_owned(), cell: h.cell, world, piece, level, turn, model });
                    }
                    if let Some((world, turn)) = end_tower {
                        let model = tables.sprawl_model_in("end_tower", level, &faction, ruins).map(str::to_owned);
                        let piece = "end_tower".to_owned();
                        cities.sprawl.push(SprawlPiece { region: key.to_owned(), cell: h.cell, world, piece, level, turn, model });
                    }
                }

                // A wall hex keeps its sprawl (capture A, Rome: `roman_sprawl_edge_14_lvl2` and a wall on one cell), its piece the
                // connection type of its road and river edges and the wall's (`set_wall_info`'s underlying connection type), so that
                // its houses follow the wall.
                for p in cities.sprawl.iter_mut().filter(|p| p.region == key && p.piece.starts_with("sprawl_edge_")) {
                    let Some(h) = hexes.iter().find(|h| h.cell == p.cell) else { continue };
                    let roads = cell_info.get(&p.cell).map_or(0, |i| i.road_mask as u32);
                    let (shape, rot) = connection_type(roads | h.edges);
                    p.piece = format!("sprawl_edge_{}", shape_digits(shape));
                    p.turn = rot;
                    p.model = tables.sprawl_model(&p.piece, p.level, &faction).map(str::to_owned);
                }
            }
        }
    }

    cities.aqueducts = tables.aqueducts.iter().filter(|a| aqueduct_regions.contains(&a.region)).cloned().collect();
    cities.notes.push(format!(
        "{no_cell} buildings in slots without a cell, {no_building} slots without a building, {no_model} buildings without a model"
    ));
    cities.notes.push(format!(
        "sprawl: {} pieces, {} with a model",
        cities.sprawl.len(),
        cities.sprawl.iter().filter(|p| p.model.is_some()).count()
    ));
    cities.notes.push(format!("slot cells: map data and startpos agree on {agree}, differ on {differ}; {from_startpos} from the startpos alone; {} aqueducts of {} in {} regions {:?}",
        cities.aqueducts.len(), tables.aqueducts.len(), aqueduct_regions.len(), aqueduct_regions));
    let mut top: Vec<(String, usize)> = unmatched.into_iter().collect();
    top.sort_by_key(|t| std::cmp::Reverse(t.1));
    if !top.is_empty() {
        cities
            .notes
            .push(format!("without a model: {}", top.iter().take(8).map(|(b, n)| format!("{b} x{n}")).collect::<Vec<_>>().join(", ")));
    }

    Ok(cities)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_types_turn_back_to_the_games_shapes() {
        assert_eq!(connection_type(0), (0, 0));
        assert_eq!(connection_type(9), (9, 0));
        assert_eq!(connection_type(18), (9, 1));
        assert_eq!(connection_type(36), (9, 2));
        assert_eq!(connection_type(33), (3, 5));
        assert_eq!(connection_type(13), (19, 2));
        assert_eq!(connection_type(63), (63, 0));
    }

    #[test]
    fn a_ring_of_hexes_is_one_wall_piece_a_hex() {
        for centre in [(10u16, 10u16), (11, 10)] {
            let ring: Vec<(u16, u16)> = (0..6).filter_map(|i| game_neighbour(centre, i)).collect();
            let hexes = wall_hexes(&wall_trace(&ring, &|_| true));
            assert_eq!(hexes.len(), 6, "{hexes:?}");
            for h in &hexes {
                // Two edges, each to a hex of the ring; the centre is inside: never an outside edge.
                assert_eq!(h.edges.count_ones(), 2, "{h:?}");
                for i in (0..6).filter(|i| h.edges & (1 << i) != 0) {
                    assert!(game_neighbour(h.cell, i).is_some_and(|n| ring.contains(&n)), "{h:?}");
                }
                let to_centre = (0..6).find(|&i| game_neighbour(h.cell, i) == Some(centre)).unwrap();
                assert_eq!(h.outside & (1 << to_centre), 0, "{h:?}");
                assert_ne!(h.outside, 0, "{h:?}");
            }
        }
    }

    #[test]
    fn hexes_outside_the_sprawl_map_are_walked_but_not_recorded() {
        let centre = (10u16, 10u16);
        let ring: Vec<(u16, u16)> = (0..6).filter_map(|i| game_neighbour(centre, i)).collect();
        let gone = ring[3];
        let hexes = wall_hexes(&wall_trace(&ring, &|c| c != gone));
        assert_eq!(hexes.len(), 5);
        assert!(hexes.iter().all(|h| h.cell != gone));
    }
}
