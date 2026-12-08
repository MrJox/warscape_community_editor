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
//! y north over the world's size, the same frame as the forests' `trees.campaign_tree_list` (`terrain_tool::prop_models`). ASSUMPTION:
//! a model stands at its cell's centre, unturned; the game's own placement (orientation, the settlement's attachment points, its sprawl
//! and walls) is not read yet.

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
    /// `sprawl_edge_<shape digits>`, `sea_sprawl_edge_<digits>`, `sea_sprawl_default`.
    pub piece: String,
    pub level: u32,
    pub turn: u32,
    pub model: Option<String>,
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

/// A main or secondary slot's turn (and a sprawl hex's without a road shape: `index` its cell). The game's is a draw of the campaign's shared random state (`x = x * 0x343fd + 0x269ec3`, turn
/// `min((x >> 16) * 6 / 0xffff, 5)`), seeded by the startpos's `RandSeed` and shared with every other draw of a new campaign: not
/// reproducible. DEVIATION: the same draw on a seed of the slot's own (its region's key and index), so that each slot keeps a turn.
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

/// A startpos slot's type (`primary`, `port`, `secondary`...), its building and, when the slot names it, the building's faction:
/// Attila's and Thrones' `REGION_BUILDING_MANAGER+3` and `REGION_BUILDING_MANAGER/BUILDING_BASE ^+2`; Rome 2's `BUILDING_MANAGER+3` and
/// `BUILDING_MANAGER/BUILDING` `^+4` (its faction `^+5`).
pub(crate) fn slot_of(slot: &RecordNode) -> (String, Option<String>, Option<String>) {
    let Some(sg) = slot.children().first() else { return (String::new(), None, None) };
    let text = |n: Option<&NodeType>| n.and_then(str_of).filter(|s| !s.is_empty()).map(str::to_owned);
    if let Some(m) = child(slot, "REGION_BUILDING_MANAGER") {
        let building = child(m, "BUILDING_BASE").and_then(|b| b.children().first().and_then(|bg| text(leaf(bg, None, 2))));
        return (text(leaf(sg, Some("REGION_BUILDING_MANAGER"), 3)).unwrap_or_default(), building, None);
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

/// The neighbour of a hex cell in a direction (RPFM's `coords.rs`: 0 the next row, then clockwise; odd columns half a row up).
fn hex_neighbour((c, r): (u16, u16), d: u32) -> Option<(u16, u16)> {
    const ODD: [(i32, i32); 6] = [(0, 1), (1, 1), (1, 0), (0, -1), (-1, 0), (-1, 1)];
    const EVEN: [(i32, i32); 6] = [(0, 1), (1, 0), (1, -1), (0, -1), (-1, -1), (-1, 0)];
    let (dx, dy) = if c % 2 == 1 { ODD } else { EVEN }.get(d as usize).copied()?;
    Some((u16::try_from(i32::from(c) + dx).ok()?, u16::try_from(i32::from(r) + dy).ok()?))
}

/// The direction of a neighbouring cell.
fn hex_direction(a: (u16, u16), b: (u16, u16)) -> Option<u32> {
    (0..6).find(|&d| hex_neighbour(a, d) == Some(b))
}

/// An edge mask as a piece shape and a rotation (RPFM's `EdgePiece::from_mask`: the smallest rotation with its first two edges set, else
/// the smallest; the rotation the smallest turning it into the mask).
fn edge_piece(mask: u32) -> (u32, u32) {
    let rot = |m: u32, k: u32| ((m << k) | (m >> ((6 - k) % 6))) & 63;
    let shape =
        (0..6).map(|k| rot(mask, k)).filter(|m| m & 3 == 3).min().unwrap_or_else(|| (0..6).map(|k| rot(mask, k)).min().unwrap_or(0));
    (shape, (0..6).find(|&k| rot(shape, k) == mask).unwrap_or(0))
}

/// A startpos slot of a settlement's expansion map (`SLOT_MAP_DATA`): its index (0 the main slot, 1 the port, then the secondary
/// ones), whether its cell is set, its zone's mask (the record's last number: the slots its zone touches, a bit an index; Mediolanum's
/// main slot 12: slots 2 and 3) and its wall walk.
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

/// A slot's wall walk (`SLOT_WALL_ARRAY`, in order); none of fewer than three cells.
fn wall_walks_of(slot: &RecordNode) -> Vec<(u16, u16)> {
    let Some(walls) = child(slot, "SLOT_WALL_ARRAY") else { return vec![] };
    let cells: Vec<(u16, u16)> = walls
        .children()
        .iter()
        .filter_map(|g| {
            let mut v = g.iter().filter_map(|n| match n {
                NodeType::U16(x) => Some(*x),
                _ => None,
            });
            Some((v.next()?, v.next()?))
        })
        .collect();
    if cells.len() > 2 { cells } else { vec![] }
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

    /// (sprawl piece type, level) -> (faction, subculture, culture, model id) rows (the same table's `sprawl_piece_type` rows).
    pub sprawl: HashMap<(String, u32), Vec<[String; 4]>>,

    /// The sprawl rows that name a building level (`building_level_key`): they stand for the others only in a settlement holding that
    /// building (Rome 2's `3c_rome_city_aurelian_walls_5`, 103 rows of `aurelian_sprawl_*`; Attila's 8 ruins rows). (sprawl piece type,
    /// level) -> (building level, row).
    pub sprawl_by_building: HashMap<(String, u32), Vec<(String, [String; 4])>>,

    /// model id -> model path (its normal state).
    pub models: HashMap<String, String>,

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

impl DisplayTables {
    /// The tables of the game's packs.
    pub fn read(schema: &Schema, list: &dyn Fn(&str) -> Vec<String>, read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Self {
        let rows = |t: &str| table_rows(schema, t, list, read);
        let get = |r: &HashMap<String, String>, k: &str| r.get(k).cloned().unwrap_or_default();
        let mut t = Self::default();
        for r in rows("factions_tables") {
            t.subculture.insert(get(&r, "key"), get(&r, "subculture"));
        }

        for r in rows("cultures_subcultures_tables") {
            t.culture.insert(get(&r, "subculture"), get(&r, "culture"));
        }

        for r in rows("campaign_settlement_display_building_ids_tables") {
            let level = get(&r, "building_level_key");
            // Attila's row names its model id; Rome 2's row key is its model id (`display_building_key` of the next table).
            let model = Some(get(&r, "building_model_id")).filter(|m| !m.is_empty()).unwrap_or_else(|| get(&r, "key"));
            let row = [get(&r, "faction"), get(&r, "sub_culture"), get(&r, "culture"), model];
            let piece = get(&r, "sprawl_piece_type");
            // An abandoned settlement's pieces (Thrones' `wall_14_abandoned_generic_lvl_1`: ruins) are not a held one's: by faction and
            // culture as empty as the held one's row before them, the walls of every capital were ruins (capture V2: Aberffro).
            if !piece.is_empty() && !get(&r, "key").contains("abandoned") {
                let at = (piece, get(&r, "sprawl_piece_level").parse().unwrap_or(0));
                // A row for a building: Rome took Rome 2's Aurelian sprawl (the first of its culture's rows) for every Roman city.
                match level.is_empty() {
                    true => t.sprawl.entry(at).or_default().push(row.clone()),
                    false => t.sprawl_by_building.entry(at).or_default().push((level.clone(), row.clone())),
                }
            }

            if !level.is_empty() {
                t.ids.entry(level).or_default().push(row);
            }
        }

        for r in rows("campaign_settlement_display_buildings_tables") {
            let flagged = ["is_slum", "is_sieged", "is_blockaded"].iter().any(|k| get(&r, k) == "true");
            let path = get(&r, "building_path").replace('\\', "/").to_lowercase();
            let id = Some(get(&r, "model_id")).filter(|m| !m.is_empty()).unwrap_or_else(|| get(&r, "display_building_key"));
            if !flagged && !path.is_empty() {
                t.models.entry(id).or_insert(path);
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

    /// The model of a sprawl piece for a faction in a settlement holding `buildings`: the rows for one of its buildings first, then the
    /// others; of those, the row of its faction, else its subculture, else its culture, else for all.
    pub fn sprawl_model(&self, piece: &str, level: u32, faction: &str, buildings: &[&str]) -> Option<&str> {
        let at = (piece.to_owned(), level);
        let held: Vec<[String; 4]> = self
            .sprawl_by_building
            .get(&at)
            .map(|rows| rows.iter().filter(|(b, _)| buildings.contains(&b.as_str())).map(|(_, r)| r.clone()).collect())
            .unwrap_or_default();
        (!held.is_empty()).then(|| self.pick(&held, faction)).flatten().or_else(|| self.pick(self.sprawl.get(&at)?, faction))
    }

    pub fn model(&self, building: &str, faction: &str) -> Option<&str> {
        self.pick(self.ids.get(building)?, faction)
    }

    /// The model of rows for a faction: the row of its faction, else its subculture, else its culture, else for all.
    fn pick(&self, rows: &[[String; 4]], faction: &str) -> Option<&str> {
        let sub = self.subculture.get(faction).map_or("", String::as_str);
        let cult = self.culture.get(sub).map_or("", String::as_str);
        let pick = |f: &dyn Fn(&[String; 4]) -> bool| rows.iter().find(|r| f(r));
        let row = pick(&|r| !r[0].is_empty() && r[0] == faction)
            .or_else(|| pick(&|r| r[0].is_empty() && !r[1].is_empty() && r[1] == sub))
            .or_else(|| pick(&|r| r[0].is_empty() && r[1].is_empty() && !r[2].is_empty() && r[2] == cult))
            .or_else(|| pick(&|r| r[0].is_empty() && r[1].is_empty() && r[2].is_empty()))?;
        self.models.get(&row[3]).map(String::as_str)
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
            // own index. The wall rings the main slot, the port and the first k linked, k the secondary slots with a building before the
            // first without (fn 0x10a3e9f0). RenderDoc, capture A: Mediolanum's zones the game filled are its main slot's and three
            // others', its walls theirs and no other slot's.
            let exp_slots = expansion.map(expansion_slots).unwrap_or_default();
            let kinds: Vec<(String, Option<String>, Option<String>)> = slots.iter().map(|s| slot_of(s)).collect();
            let secondary_kind = |k: &str| k != "primary" && k != "port";
            let built = kinds.iter().filter(|(k, b, _)| secondary_kind(k) && b.is_some()).count();
            let walled_steps = kinds.iter().filter(|(k, _, _)| secondary_kind(k)).take_while(|(_, b, _)| b.is_some()).count();
            let order = expansion_order(&exp_slots, built, key);
            let first: std::collections::HashSet<usize> = exp_slots.iter().filter(|s| s.index < 2 && s.set).map(|s| s.index).collect();
            let linked: std::collections::HashSet<usize> = first.iter().copied().chain(order.iter().copied()).collect();
            let ringed: std::collections::HashSet<usize> = first.iter().copied().chain(order.iter().take(walled_steps).copied()).collect();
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

                // The owner: the region's settlement's (Attila, Thrones), else the building's own (Rome 2's slots name it).
                let model = building
                    .as_deref()
                    .and_then(|b| tables.model(b, faction.as_deref().filter(|_| owner.is_empty()).unwrap_or(&owner)))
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
            let faction = owner.clone();
            let held: Vec<&str> = kinds.iter().filter_map(|(_, b, _)| b.as_deref()).collect();
            let main = kinds.iter().find(|(k, _, _)| k == "primary").and_then(|(_, b, _)| b.as_deref());
            let capital = if capitals.is_empty() { tables.is_capital(key, main) } else { capitals.contains(key) };
            // Per sprawl cell: the zones' slots, the map's road and river edges, their union.
            let mut cell_info: HashMap<(u16, u16), (i64, i64, i64, i64)> = HashMap::new();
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
                        _,
                        coast_shape,
                        coast_turn,
                    ] = v[..]
                    else {
                        continue;
                    };
                    cell_info.insert((c as u16, r as u16), (zone_slots, road_edges, river_edges, road_mask));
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
                    let (piece, turn) = if water != 0 {
                        let shape = coast_shape as u32;
                        let piece = if [3, 7, 15, 31].contains(&shape) {
                            format!("sea_sprawl_edge_{}", shape_digits(shape))
                        } else {
                            "sea_sprawl_default".to_owned()
                        };
                        (piece, coast_turn as u32)
                    } else {
                        // A hex without a road shape takes a turn the game draws when the campaign starts (fn 0x10a315f0: from its
                        // shared random state; not reproducible): DEVIATION, the same draw on a seed of the hex's own (`land_turn`).
                        let turn = if road_shape == 0 {
                            land_turn(key, usize::from(c as u16) << 16 | usize::from(r as u16))
                        } else {
                            road_turn as u32
                        };
                        (format!("sprawl_edge_{}", shape_digits(road_shape as u32)), turn)
                    };

                    let cell = (c as u16, r as u16);
                    let model = tables.sprawl_model(&piece, level, &faction, &held).map(str::to_owned);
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
                cities.slots[i].model = tables.sprawl_model("empty_slot", 1, &owner, &held).map(str::to_owned);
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

            // The walls of a major settlement (RPFM: Attila walls its major settlements): every slot's wall walk (`SLOT_WALL_ARRAY`, in
            // order), the cells on the outer edge of the zones' union only (ASSUMPTION: the game drops the walls between touching zones),
            // each cell a `wall_<shape>` of the directions to the walk's previous and next cells, `gatehouse_` where a road crosses
            // (`river_gatehouse_` a river), `_inverse` when the edge before its turn leads into the zones (a straight 14 is turned half a
            // turn instead), as the game's `FUN_10aecb70` / `FUN_10af7850` choose them (the side by the captures: V2's Aberffro and capture
            // A's Rome draw `wall_13` where "out of" gave `_inverse` at the same turn, and every straight 14 half a turn from it); a
            // connecting tower between two cells of a walk.
            let walled = capital;
            let walks: Vec<Vec<(u16, u16)>> =
                exp_slots.iter().filter(|s| ringed.contains(&s.index) && !s.walk.is_empty()).map(|s| s.walk.clone()).collect();
            let inside = |c: (u16, u16)| cell_info.get(&c).is_some_and(|i| (0..32).any(|k| i.0 & (1 << k) != 0 && ringed.contains(&k)));
            let outer = |c: (u16, u16)| (0..6).any(|d| !hex_neighbour(c, d).is_some_and(inside));
            // Not on water (fn 0x10b2a7e0 draws a wall cell that is active and not water): a port's zone rings the harbour, where the game
            // has no wall (capture V2, Aberffro's ring stood in the sea).
            let on_wall: std::collections::HashSet<(u16, u16)> =
                walks.iter().flatten().copied().filter(|&c| outer(c) && !water(c)).collect();
            if walled && !on_wall.is_empty() {
                // A wall's cell keeps its sprawl (capture A, Rome: `roman_sprawl_edge_14_lvl2` and a wall on one cell), its piece's
                // shape traced again from the cell's road and river edges and the wall's two (fn 0x10a7c610: the hex's road shape
                // from `maphex + 9 | inmask`), so that its houses follow the wall. Walls, gates and towers are of level 1 (fn
                // 0x10af4df0's `%s_%d`).
                let level = 1;
                let mut wall_masks: HashMap<(u16, u16), u32> = HashMap::new();
                for walk in &walks {
                    let n = walk.len();
                    for (i, &cell) in walk.iter().enumerate().filter(|(_, c)| on_wall.contains(c)) {
                        let (prev, next) = (walk[(i + n - 1) % n], walk[(i + 1) % n]);
                        let mask = [prev, next].iter().filter_map(|&o| hex_direction(cell, o)).fold(0u32, |m, d| m | (1 << d));
                        if mask.count_ones() != 2 {
                            continue;
                        }

                        *wall_masks.entry(cell).or_default() |= mask;
                        let (shape, rot) = edge_piece(mask);
                        let zone_mask = (0..6).filter(|&d| hex_neighbour(cell, d).is_some_and(inside)).fold(0u32, |m, d| m | (1 << d));
                        let edge = 1 << ((rot + 5) % 6);
                        let inward = zone_mask & edge == edge;
                        // A gate where the cell has road or river edges (field 7), a road's where it has road edges (field 4): fn
                        // 0x10a7c5c0; the game does not ask whether they cross the wall.
                        let (roads, both) = cell_info.get(&cell).map_or((0, 0), |i| (i.1 as u32, i.3 as u32));
                        let kind = if both == 0 || shape == 0 {
                            "wall_"
                        } else if roads != 0 {
                            "gatehouse_"
                        } else {
                            "river_gatehouse_"
                        };
                        let base = format!("{kind}{}", shape_digits(shape));
                        let (piece, turn) = match (inward, shape) {
                            (true, 9) => (base, (rot + 3) % 6),
                            (true, _) => (format!("{base}_inverse"), rot),
                            _ => (base, rot),
                        };

                        let model = tables
                            .sprawl_model(&piece, level, &faction, &held)
                            .or_else(|| tables.sprawl_model(&piece.replacen(kind, "wall_", 1), level, &faction, &held))
                            .map(str::to_owned);
                        cities.sprawl.push(SprawlPiece { region: key.to_owned(), cell, world: centre(cell), piece, level, turn, model });
                    }

                    // A connecting tower between each two cells of the walk (`FUN_10aecb70`: halfway, turned by the step's direction, half a
                    // turn more when the edge before it leads out of the zone; `FUN_10af7610` names it `tower`). The game's are half a turn
                    // from that reading (RenderDoc, capture A: 204 of 204 towers): turned by three sixths more.
                    for (i, &cell) in walk.iter().enumerate().filter(|(_, c)| on_wall.contains(c)) {
                        let next = walk[(i + 1) % n];
                        let Some(d) = hex_direction(cell, next).filter(|_| on_wall.contains(&next)) else { continue };
                        let zone_mask = (0..6).filter(|&e| hex_neighbour(cell, e).is_some_and(inside)).fold(0u32, |m, e| m | (1 << e));
                        let turn = if zone_mask & (1 << ((d + 5) % 6)) == 0 { d } else { (d + 3) % 6 };
                        let (a, b) = (centre(cell), centre(next));
                        let model = tables.sprawl_model("tower", level, &faction, &held).map(str::to_owned);
                        cities.sprawl.push(SprawlPiece {
                            region: key.to_owned(),
                            cell,
                            world: ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0),
                            piece: "tower".to_owned(),
                            level,
                            turn,
                            model,
                        });
                    }
                }

                for p in cities.sprawl.iter_mut().filter(|p| p.region == key && p.piece.starts_with("sprawl_edge_")) {
                    let Some(&wall) = wall_masks.get(&p.cell) else { continue };
                    let roads = cell_info.get(&p.cell).map_or(0, |i| i.3 as u32);
                    let (shape, rot) = edge_piece((roads | wall) & 63);
                    p.piece = format!("sprawl_edge_{}", shape_digits(shape));
                    p.turn = rot;
                    p.model = tables.sprawl_model(&p.piece, p.level, &faction, &held).map(str::to_owned);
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
