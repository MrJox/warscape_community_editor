//! `map_data.esf`, the campaign map's regions as the game loads them, built from a [`MapHex`] as Attila's Assembly Kit builds it (the
//! same bytes), and read back into what it keeps of one.
//!
//! ```text
//! MAP_DATA
//!   THEATRES_AND_REGIONS_FOR_UI    the theatre's name and bounds, every settlement's region and place
//!   REGIONS_DATA
//!     trade_nodes, bridges         empty
//!     theatres/CAMPAIGN_THEATRE    bounds, name; HEX_MAP_DATA: width, height, 7 bytes a hex
//!     bounds
//!     REGIONS_BLOCK/REGION_DATA    name, sea flag, bounds, the regions it touches, its areas, its settlement, its dock
//!     climates, ground types, attritions, the regions' colours
//! ```
//!
//! A hex's bytes: its region's low byte; its area's place in the region over the region's ninth bit; ground type; climate; attrition + 1;
//! road edges; river edges.
//!
//! Ported from CAIME's `AttilaMapDataWriter`, `MapDataEsfParts`, `MapDataModel` and `MapDataReader` (see THIRD_PARTY.md).

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};
use std::io::Cursor;

use rpfm_lib::files::Encodeable;
use rpfm_lib::files::esf::{
    BoolNode, Coordinates2DNode, ESF, ESFSignature, I32Node, NodeType, RecordNode, RecordNodeFlags, U32Node, VecU32Node,
};

use super::super::esf::{self, MAP_DATA, child, hex_map_data, regions_data, str_of, u32_of};
use super::areas::{Area, AreaKind, Areas, Link, Links, links};
use super::grid::{Geometry, Grid, HexRect};
use super::map_hex::MapHex;
use super::settlements::{Hexes, Settlement};

/// The colour of a region the source has none for.
const NO_COLOUR: u32 = 0xFFFF_FF00;

/// What fits in the file: a region number's bits, and an area's within its region.
const REGION_BITS: usize = 9;
const AREA_BITS: usize = 7;

const HEX_BYTES: usize = 7;

/// The map's playable area, from its first `campaign_map_playable_areas` row.
#[derive(Clone, Debug, PartialEq)]
pub struct Theatre {
    /// The row's `index`.
    pub name: String,

    /// Its `maxx`: the world's width, which sets the hexes' size.
    pub max_x: f32,
}

/// What a map's earlier `map_data.esf` has that its hexes don't say ([`Contents::earlier`]); empty for a new map.
#[derive(Clone, Debug, Default)]
pub struct Earlier {
    /// The settlements whose slots all stand on the main one's hexes, and how many slots each has (the port not counted): The Dawnless
    /// Days' are made that way after the map is built.
    pub stacked: BTreeMap<String, usize>,

    /// How many slots a town that is not on the earlier map has, without a port and with one, where the map's towns are stacked.
    pub stacked_new: Option<[usize; 2]>,

    /// Its areas' centres: of two hexes exactly as near an area's middle, the later builds of the Assembly Kit take one or the other.
    pub centres: HashSet<usize>,
}

/// What the builder works out from a map's hexes.
pub struct MapModel<'a> {
    pub hex: &'a MapHex,
    pub grid: Grid,
    pub geometry: Geometry,

    /// Every hex's region.
    pub regions: Vec<usize>,
    pub areas: Areas,

    /// Every region's sea flag, the regions it touches, its hexes' rectangle and its settlement.
    pub sea: Vec<bool>,
    pub links: Vec<Links>,
    pub rects: Vec<HexRect>,
    pub settlements: Vec<Option<Settlement>>,
}

impl<'a> MapModel<'a> {
    pub fn new(hex: &'a MapHex, max_x: f32, earlier: &Earlier) -> Result<Self, String> {
        let count = hex.region_count();
        let grid = Grid { width: hex.width, height: hex.height };
        if grid.width < 2 || grid.height == 0 {
            return Err("the map needs at least two columns of hexes".to_owned());
        }

        let regions: Vec<usize> = hex.cells.iter().filter_map(|c| c.region().map(|r| r as usize).filter(|&r| r < count)).collect();
        if regions.len() != hex.cells.len() {
            return Err(format!("{} hexes have no region: every hex needs one", hex.cells.len() - regions.len()));
        }

        let geometry = Geometry::new(max_x, grid);
        let areas = Areas::new(&hex.cells, &regions, count, grid, &geometry, &earlier.centres);
        let sea = areas.sea_flags();
        let links = links(&regions, grid, &areas.kinds, &sea);
        let mut rects = vec![HexRect::NONE; count];
        for (h, &r) in regions.iter().enumerate() {
            rects[r].add((grid.column(h), grid.row(h)));
        }
        let hexes = Hexes { cells: &hex.cells, regions: &regions, grid };
        let mut settlements: Vec<Option<Settlement>> = vec![None; count];
        for (r, name) in hex.land_regions.iter().enumerate().filter(|(r, _)| !areas.of_region[*r].is_empty()) {
            let mut s = hexes.settlement(r, &rects[r]);
            if let (Some(s), Some(&n)) = (&mut s, earlier.stacked.get(name)) {
                s.slots = vec![s.slots[0].clone(); n.max(1)];
            }
            settlements[r] = s;
        }
        Ok(Self { hex, grid, geometry, areas, sea, links, rects, settlements, regions })
    }

    /// The `map_data.esf` of it, dated `date` (seconds since 1970).
    pub fn build(&self, theatre: &Theatre, date: u32) -> Result<Vec<u8>, String> {
        let areas = self.areas.of_region.iter().map(Vec::len).max().unwrap_or(0);
        if self.sea.len() > 1 << REGION_BITS {
            return Err(format!("the map has {} regions, and the file holds up to {}", self.sea.len(), 1 << REGION_BITS));
        }
        if areas > 1 << AREA_BITS {
            let r = self.areas.of_region.iter().position(|a| a.len() == areas).unwrap_or(0);
            let name = self.hex.regions().nth(r).map_or("", String::as_str);
            return Err(format!("{name} is in {areas} separate pieces, and the file holds up to {} a region", 1 << AREA_BITS));
        }

        let regions = self.hex.regions().enumerate().map(|(r, name)| vec![record("REGION_DATA", 0, self.region(r, name))]).collect();
        let mut colours = VecU32Node::default();
        colours.set_value(self.colours()).set_optimized(true);
        let data = vec![
            record("trade_nodes", 0, vec![block("trade_nodes", vec![])]),
            record("bridges", 0, vec![NodeType::Coord3dArray(vec![])]),
            block("theatres", vec![vec![record("CAMPAIGN_THEATRE", 3, self.theatre(theatre))]]),
            coord((0.0, 0.0)),
            coord(self.geometry.max),
            block("REGIONS_BLOCK", regions),
            NodeType::AsciiArray(self.hex.climates.clone()),
            NodeType::AsciiArray(self.hex.grounds().cloned().collect()),
            NodeType::AsciiArray(self.hex.attritions.clone()),
            NodeType::U32Array(colours),
        ];
        let root = vec![block("THEATRES_AND_REGIONS_FOR_UI", vec![vec![self.for_ui(theatre)]]), record("REGIONS_DATA", 0, data)];
        let mut file = ESF::default();
        file.set_signature(ESFSignature::CAAB);
        file.set_creation_date(date);
        file.set_root_node(record("MAP_DATA", 0, root));
        let mut out = Cursor::new(Vec::new());
        file.encode(&mut out, &None).map_err(|e| format!("{MAP_DATA}: {e}"))?;
        Ok(out.into_inner())
    }

    fn for_ui(&self, theatre: &Theatre) -> NodeType {
        let keys = self
            .settlements
            .iter()
            .zip(self.hex.regions())
            .filter_map(|(s, name)| {
                let h = s.as_ref()?.ui_hex();
                Some(vec![ascii(name), coord(self.geometry.centre((self.grid.column(h), self.grid.row(h))))])
            })
            .collect();
        let group = vec![ascii(&theatre.name), coord((0.0, 0.0)), coord(self.geometry.max), block("REGION_KEYS", keys)];
        record("THEATRE", 0, group)
    }

    fn theatre(&self, theatre: &Theatre) -> Vec<NodeType> {
        let hexes = vec![u32_node(self.grid.width), u32_node(self.grid.height), NodeType::U8Array(self.hex_bytes())];
        vec![coord((0.0, 0.0)), coord(self.geometry.max), ascii(&theatre.name), record("HEX_MAP_DATA", 3, hexes)]
    }

    fn hex_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.hex.cells.len() * HEX_BYTES);
        for (h, c) in self.hex.cells.iter().enumerate() {
            let region = self.regions[h];
            let area = self.areas.areas[self.areas.of_hex[h]].index;
            out.extend([
                region as u8,
                (area << 1 | region >> 8 & 1) as u8,
                c.ground().unwrap_or(u8::MAX),
                c.climate().unwrap_or(u8::MAX),
                c.attrition().map_or(0, |a| a + 1),
                c.roads(),
                c.rivers(),
            ]);
        }
        out
    }

    fn region(&self, r: usize, name: &str) -> Vec<NodeType> {
        let links = |list: &[Link]| list.iter().map(|&(r, n)| vec![NodeType::U16(r as u16), NodeType::U16(n as u16)]).collect();
        let l = &self.links[r];
        let mut g = vec![ascii(name), NodeType::U8(u8::from(self.sea[r]))];
        g.extend(self.region_bounds(r));
        g.extend([
            block("CONNECTIVITY_DIRECT_TRAVERSABLE_SAME", links(&l.crossed_same)),
            block("CONNECTIVITY_DIRECT_NONTRAVERSABLE_SAME", links(&l.blocked_same)),
            block("CONNECTIVITY_DIRECT_TRAVERSABLE_OTHER", links(&l.crossed_other)),
            block("CONNECTIVITY_DIRECT_NONTRAVERSABLE_OTHER", links(&l.blocked_other)),
            block("CONNECTIVITY_LAND_INDIRECT_VIA_FORD", vec![]),
        ]);
        let areas = self.areas.of_region[r].iter().map(|&a| vec![self.area(&self.areas.areas[a])]).collect();
        g.push(block("REGION_AREAS", areas));
        let settlement = self.settlements[r].as_ref();
        let mut has = BoolNode::default();
        has.set_value(settlement.is_some()).set_optimized(true);
        g.push(NodeType::Bool(has));
        g.extend(settlement.map(|s| self.settlement(s)));

        // Always 0 (its meaning unknown), then the dock's sea region and hex.
        let mut zero = I32Node::default();
        zero.set_optimized(true);
        g.push(NodeType::I32(zero));
        let dock = settlement.and_then(|s| s.dock);
        g.push(NodeType::U16(dock.map_or(u16::MAX, |h| self.regions[h] as u16)));
        g.extend(dock.map_or([NodeType::U16(0), NodeType::U16(0)], |h| self.place(h)));
        g
    }

    /// A region's world bounds (its areas' together, which differ from its hexes' when each area is a column wide), rectangle and hexes.
    fn region_bounds(&self, r: usize) -> Vec<NodeType> {
        let areas = || self.areas.of_region[r].iter().map(|&a| &self.areas.areas[a]);
        let world = areas()
            .map(|a| self.geometry.bounds(&a.rect))
            .reduce(|[a, b], [c, d]| [(a.0.min(c.0), a.1.min(c.1)), (b.0.max(d.0), b.1.max(d.1))]);
        let rect = if world.is_some() { self.rects[r] } else { HexRect { min: (0, 0), max: (0, 0) } };
        let mut g = world.unwrap_or_default().map(coord).to_vec();
        g.extend(corners(&rect));
        g.push(u32_node(areas().map(|a| a.hexes).sum()));
        g
    }

    fn area(&self, a: &Area) -> NodeType {
        let packed = |list: &[usize]| {
            let pack = |&a: &usize| (self.areas.areas[a].index << REGION_BITS | self.areas.areas[a].region) as u16;
            NodeType::U16Array(list.iter().map(pack).collect())
        };
        let mut g = vec![NodeType::U8(a.kind as u8)];
        g.extend(self.geometry.bounds(&a.rect).map(coord));
        g.push(NodeType::U16(a.group as u16));
        g.extend(corners(&a.rect));
        g.extend([packed(&a.crossed), packed(&a.blocked)]);
        g.extend(self.place(a.centre));
        g.push(u32_node(a.hexes));
        record("REGION_AREA_DATA", 2, g)
    }

    fn settlement(&self, s: &Settlement) -> NodeType {
        let hexes = |name: &str, list: &[usize]| block(name, list.iter().map(|&h| self.place(h).to_vec()).collect());
        let row = s.rect.max.0 - s.rect.min.0 + 1;
        let mut bits = vec![0u8; (row * (s.rect.max.1 - s.rect.min.1 + 1)).div_ceil(8) as usize];
        for &h in &s.footprint {
            let bit = (self.grid.row(h) - s.rect.min.1) * row + self.grid.column(h) - s.rect.min.0;
            bits[bit as usize / 8] |= 1 << (bit % 8);
        }
        let mut footprint = corners(&s.rect).to_vec();
        footprint.extend([u32_node(row), NodeType::U8Array(bits)]);
        let slots = s
            .slots
            .iter()
            .map(|slot| vec![hexes("SLOT_POSITIONS_BLOCK", &slot.positions), hexes("SLOT_AREA_BLOCK", &slot.hexes)])
            .collect();
        let group = vec![
            record("LOGICAL_POSITION_BIT_ARRAY", 0, footprint),
            block("SLOT_ARRAY_BLOCK", slots),
            hexes("PORT_POSITIONS_BLOCK", &s.port.positions),
            hexes("PORT_AREA_BLOCK", &s.port.hexes),
        ];
        record("SETTLEMENT_INFO", 0, group)
    }

    fn place(&self, h: usize) -> [NodeType; 2] {
        [NodeType::U16(self.grid.column(h) as u16), NodeType::U16(self.grid.row(h) as u16)]
    }

    fn colours(&self) -> Vec<u32> {
        let m = self.hex;
        let of = |n: usize, list: &'a [u32]| (0..n).map(|r| list.get(r).copied().unwrap_or(NO_COLOUR));
        of(m.land_regions.len(), &m.land_colours).chain(of(m.sea_regions.len(), &m.sea_colours)).collect()
    }
}

fn record(name: &str, version: u8, group: Vec<NodeType>) -> NodeType {
    let mut r = RecordNode::default();
    r.set_record_flags(RecordNodeFlags::IS_RECORD_NODE);
    r.set_version(version);
    r.set_name(name.to_owned());
    r.set_children(vec![group]);
    NodeType::Record(Box::new(r))
}

/// A record of several groups.
fn block(name: &str, groups: Vec<Vec<NodeType>>) -> NodeType {
    let mut r = RecordNode::default();
    r.set_record_flags(RecordNodeFlags::IS_RECORD_NODE | RecordNodeFlags::HAS_NESTED_BLOCKS);
    r.set_name(name.to_owned());
    r.set_children(groups);
    NodeType::Record(Box::new(r))
}

fn coord((x, y): (f32, f32)) -> NodeType {
    let mut c = Coordinates2DNode::default();
    c.set_x(x).set_y(y);
    NodeType::Coord2d(c)
}

fn u32_node(v: u32) -> NodeType {
    let mut n = U32Node::default();
    n.set_value(v).set_optimized(true);
    NodeType::U32(n)
}

fn ascii(t: &str) -> NodeType {
    NodeType::Ascii(t.to_owned())
}

fn corners(r: &HexRect) -> [NodeType; 4] {
    [r.min.0, r.min.1, r.max.0, r.max.1].map(|v| NodeType::U16(v as u16))
}

/// What a `map_data.esf` keeps of a `map.hex`.
pub struct Contents {
    pub theatre: Theatre,
    pub date: u32,
    pub width: u32,
    pub height: u32,
    pub regions: Vec<RegionInfo>,
    pub grounds: Vec<String>,
    pub climates: Vec<String>,
    pub attritions: Vec<String>,
    pub hexes: Vec<HexInfo>,

    /// Its areas' centres.
    pub centres: HashSet<usize>,
}

pub struct RegionInfo {
    pub name: String,
    pub sea: bool,
    pub colour: u32,

    /// Its settlement's footprint, slots (the main one, then slots 2 upwards) and port.
    pub footprint: Vec<usize>,
    pub slots: Vec<Vec<usize>>,
    pub port: Vec<usize>,
}

#[derive(Clone, Copy)]
pub struct HexInfo {
    pub region: usize,
    pub kind: AreaKind,
    pub ground: Option<u8>,
    pub climate: Option<u8>,
    pub attrition: Option<u8>,
    pub roads: u8,
    pub rivers: u8,
}

impl Contents {
    #[must_use]
    pub fn earlier(&self) -> Earlier {
        let stacked: Vec<&RegionInfo> = self.regions.iter().filter(|r| r.is_stacked()).collect();
        let towns = self.regions.iter().filter(|r| !r.slots.is_empty()).count();
        let usual = |port: bool| {
            let mut counts: BTreeMap<usize, usize> = BTreeMap::new();
            let like = stacked.iter().filter(|r| r.port.is_empty() != port);
            like.for_each(|r| *counts.entry(r.slots.len()).or_default() += 1);
            counts.into_iter().max_by_key(|&(slots, n)| (n, Reverse(slots))).map(|(slots, _)| slots)
        };
        let new = usual(false).or(usual(true)).filter(|_| stacked.len() * 2 > towns);
        Earlier {
            stacked: stacked.iter().map(|r| (r.name.clone(), r.slots.len())).collect(),
            stacked_new: new.map(|n| [n, usual(true).unwrap_or(n)]),
            centres: self.centres.clone(),
        }
    }

    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        let missing = |what: &str| format!("{MAP_DATA}: no {what}");
        let file = esf::decode(MAP_DATA, bytes)?;
        let data = regions_data(esf::root(MAP_DATA, &file)?)?;
        let theatre = esf::at(data, &["theatres", "CAMPAIGN_THEATRE"]).ok_or_else(|| missing("theatre"))?;
        let flat = |r: &'_ RecordNode| r.children().iter().flatten().cloned().collect::<Vec<_>>();
        let theatre_nodes = flat(theatre);
        let theatre = Theatre {
            name: theatre_nodes.iter().find_map(str_of).ok_or_else(|| missing("theatre name"))?.to_owned(),
            max_x: theatre_nodes
                .iter()
                .filter_map(|n| if let NodeType::Coord2d(c) = n { Some(*c.x()) } else { None })
                .nth(1)
                .ok_or_else(|| missing("theatre bounds"))?,
        };

        let grid = hex_map_data(data).ok_or_else(|| missing("HEX_MAP_DATA"))?;
        let nodes = flat(grid);
        let (Some(width), Some(height), Some(NodeType::U8Array(raw))) =
            (nodes.first().and_then(u32_of), nodes.get(1).and_then(u32_of), nodes.get(2))
        else {
            return Err(missing("hexes"));
        };
        if *grid.version() != 3 || raw.len() != width as usize * height as usize * HEX_BYTES {
            return Err(format!("{MAP_DATA}: its hexes are not as Attila's"));
        }

        let mut lists = data.children().iter().flatten().filter_map(|n| match n {
            NodeType::AsciiArray(l) => Some(l.clone()),
            _ => None,
        });
        let mut list = || lists.next().ok_or_else(|| missing("name lists"));
        let (climates, grounds, attritions) = (list()?, list()?, list()?);
        let colours = data
            .children()
            .iter()
            .flatten()
            .find_map(|n| if let NodeType::U32Array(v) = n { Some(v.value().clone()) } else { None })
            .ok_or_else(|| missing("region colours"))?;

        let mut regions = Vec::new();
        let mut kinds: Vec<Vec<AreaKind>> = Vec::new();
        let mut centres = HashSet::new();
        let block = child(data, "REGIONS_BLOCK").ok_or_else(|| missing("REGIONS_BLOCK"))?;
        for (i, r) in esf::records_named(block, "REGION_DATA").enumerate() {
            let nodes = flat(r);
            let mut info = RegionInfo {
                name: nodes.first().and_then(str_of).ok_or_else(|| missing("region name"))?.to_owned(),
                sea: nodes.get(1).and_then(u32_of) == Some(1),
                colour: colours.get(i).copied().unwrap_or(NO_COLOUR),
                footprint: Vec::new(),
                slots: Vec::new(),
                port: Vec::new(),
            };
            if let Some(s) = child(r, "SETTLEMENT_INFO") {
                let hexes = |r: &RecordNode, name: &str| child(r, name).map(|b| hex_list(b.children(), width)).unwrap_or_default();
                info.footprint = footprint(s, width).ok_or_else(|| missing("settlement footprint"))?;
                info.port = hexes(s, "PORT_AREA_BLOCK");
                for g in child(s, "SLOT_ARRAY_BLOCK").map(RecordNode::children).into_iter().flatten() {
                    let slot = esf::record_in(g, "SLOT_AREA_BLOCK").map(|b| hex_list(b.children(), width));
                    info.slots.push(slot.unwrap_or_default());
                }
            }
            let areas = child(r, "REGION_AREAS").ok_or_else(|| missing("REGION_AREAS"))?;
            kinds.push(
                esf::records_named(areas, "REGION_AREA_DATA")
                    .map(|a| a.children().first().and_then(|g| u32_of(g.first()?)).and_then(|k| AreaKind::from_u8(k as u8)))
                    .collect::<Option<_>>()
                    .ok_or_else(|| format!("{MAP_DATA}: an area of {} is of an unknown kind", info.name))?,
            );
            for g in esf::records_named(areas, "REGION_AREA_DATA").filter_map(|a| a.children().first()) {
                // The centre's column and row, before the count of hexes.
                centres.extend(g.len().checked_sub(3).and_then(|i| hex_at(&g[i..], width)));
            }
            regions.push(info);
        }

        let named = |v: u8, names: &[String]| (usize::from(v) < names.len()).then_some(v);
        let hexes = raw
            .chunks_exact(HEX_BYTES)
            .map(|b| {
                let region = usize::from(b[0]) | usize::from(b[1] & 1) << 8;
                let kind = kinds.get(region)?.get(usize::from(b[1] >> 1))?;
                Some(HexInfo {
                    region,
                    kind: *kind,
                    ground: named(b[2], &grounds),
                    climate: named(b[3], &climates),
                    attrition: b[4].checked_sub(1).and_then(|a| named(a, &attritions)),
                    roads: b[5],
                    rivers: b[6],
                })
            })
            .collect::<Option<_>>()
            .ok_or_else(|| format!("{MAP_DATA}: a hex is in an area its region doesn't have"))?;
        Ok(Self { theatre, date: *file.creation_date(), width, height, regions, grounds, climates, attritions, hexes, centres })
    }
}

impl RegionInfo {
    /// Whether its slots all stand on the main one's hexes ([`Earlier::stacked`]).
    #[must_use]
    pub fn is_stacked(&self) -> bool {
        self.slots.len() > 1 && self.slots.iter().all(|s| s == &self.slots[0])
    }
}

fn hex_list(groups: &[Vec<NodeType>], width: u32) -> Vec<usize> {
    groups.iter().filter_map(|g| hex_at(g, width)).collect()
}

/// The hex of a column and a row.
fn hex_at(g: &[NodeType], width: u32) -> Option<usize> {
    Some(u32_of(g.get(1)?)? as usize * width as usize + u32_of(g.first()?)? as usize)
}

fn footprint(settlement: &RecordNode, width: u32) -> Option<Vec<usize>> {
    let g = child(settlement, "LOGICAL_POSITION_BIT_ARRAY")?.children().first()?;
    let (c, r, row) = (u32_of(g.first()?)?, u32_of(g.get(1)?)?, u32_of(g.get(4)?)?.max(1));
    let NodeType::U8Array(bits) = g.get(5)? else { return None };
    let on = |b: &u32| bits[*b as usize / 8] >> (b % 8) & 1 == 1;
    Some((0..bits.len() as u32 * 8).filter(on).map(|b| ((r + b / row) * width + c + b % row) as usize).collect())
}
