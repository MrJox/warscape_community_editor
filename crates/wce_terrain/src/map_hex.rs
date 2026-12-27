//! `map.hex`, a campaign map's hexes as they are painted (`raw_data/campaign_maps/<map>/map.hex` of the Assembly Kit; CAIME's file).
//!
//! ```text
//! u32 major, u32 minor               0x0F Attila (0x0D the first Rome II maps, 8 bytes a cell); from 0x12 on other games', not read
//! sized text game, map               u32 length + ASCII
//! sized text lists (u32 count)       land regions, sea regions, land ground types, sea ground types, climates, attritions
//! u32 lists                          the land regions' colours, the sea regions'
//! u32 width, height, the cells       row by row from the south
//! u32 CRC-32 of all before
//! ```
//!
//! A cell's bits (indices are stored + 1, 0 none; region numbers count the land list, then the sea list):
//!
//! ```text
//! 0     0-1 land, sea, beach, cliff; 3-7 + byte 1  region
//! 2     3 impassable; 4-7 town slot (0 main, 1 port, 2.. the others)
//! 3     0 town sprawl; 1-6 road edges; 7 bridge
//! 4     0-5 river edges; 6-7 + byte 5's 0-3  trade route edges
//! 5     4-7 + byte 6's 0-2  ground type; byte 6's 3-7 attrition
//! 7     1-7 climate
//! 8     0-2 restriction level
//! 15    2-7 region border edges
//! ```
//!
//! An edge mask's bit `i` is the neighbour in `wce_terrain_io::attila::hex::neighbour`'s direction `i`. The other bits are kept as they are.
//!
//! Ported from CAIME's `MapHexFile` (see THIRD_PARTY.md).

use wce_formats::bytes::crc32;

use crate::hex_grid::Grid;

/// The minor version Attila's maps have; 0x0D has 8 bytes a cell instead of 16.
pub const ATTILA_VERSION: u32 = 0x0F;
const SMALL_CELLS_VERSION: u32 = 0x0D;

/// The town slots with a meaning of their own.
pub const MAIN_SLOT: u8 = 0;
pub const PORT_SLOT: u8 = 1;

/// What a cell is, before impassable, bridge and the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Terrain {
    Land = 0,
    Sea = 1,
    Beach = 2,
    Cliff = 3,
}

/// A cell's 16 bytes (the last 8 zero in an 8-byte map).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cell(pub [u8; 16]);

impl Cell {
    /// `len` bits from bit `at` of the little-endian cell.
    fn bits(&self, at: u32, len: u32) -> u32 {
        let v = u128::from_le_bytes(self.0) >> at;
        (v & ((1 << len) - 1)) as u32
    }

    fn set_bits(&mut self, at: u32, len: u32, value: u32) {
        let mask = ((1u128 << len) - 1) << at;
        let v = u128::from_le_bytes(self.0) & !mask | (u128::from(value) << at) & mask;
        self.0 = v.to_le_bytes();
    }

    fn index(&self, at: u32, len: u32) -> Option<u32> {
        self.bits(at, len).checked_sub(1)
    }

    fn set_index(&mut self, at: u32, len: u32, value: Option<u32>) {
        self.set_bits(at, len, value.map_or(0, |v| v + 1));
    }

    #[must_use]
    pub fn terrain(&self) -> Terrain {
        match self.bits(0, 2) {
            0 => Terrain::Land,
            1 => Terrain::Sea,
            2 => Terrain::Beach,
            _ => Terrain::Cliff,
        }
    }

    pub fn set_terrain(&mut self, t: Terrain) {
        self.set_bits(0, 2, t as u32);
    }

    #[must_use]
    pub fn is_sea(&self) -> bool {
        self.terrain() == Terrain::Sea
    }

    /// Its region, counting the land regions then the sea's.
    #[must_use]
    pub fn region(&self) -> Option<u32> {
        self.index(3, 13)
    }

    pub fn set_region(&mut self, region: Option<u32>) {
        self.set_index(3, 13, region);
    }

    #[must_use]
    pub fn is_passable(&self) -> bool {
        self.bits(19, 1) == 0
    }

    pub fn set_passable(&mut self, on: bool) {
        self.set_bits(19, 1, u32::from(!on));
    }

    /// Its town slot: [`MAIN_SLOT`], [`PORT_SLOT`], then the others.
    #[must_use]
    pub fn slot(&self) -> Option<u8> {
        self.index(20, 4).map(|s| s as u8)
    }

    pub fn set_slot(&mut self, slot: Option<u8>) {
        self.set_index(20, 4, slot.map(u32::from));
    }

    #[must_use]
    pub fn is_sprawl(&self) -> bool {
        self.bits(24, 1) != 0
    }

    pub fn set_sprawl(&mut self, on: bool) {
        self.set_bits(24, 1, u32::from(on));
    }

    #[must_use]
    pub fn roads(&self) -> u8 {
        self.bits(25, 6) as u8
    }

    pub fn set_roads(&mut self, edges: u8) {
        self.set_bits(25, 6, u32::from(edges));
    }

    #[must_use]
    pub fn is_bridge(&self) -> bool {
        self.bits(31, 1) != 0
    }

    pub fn set_bridge(&mut self, on: bool) {
        self.set_bits(31, 1, u32::from(on));
    }

    #[must_use]
    pub fn rivers(&self) -> u8 {
        self.bits(32, 6) as u8
    }

    pub fn set_rivers(&mut self, edges: u8) {
        self.set_bits(32, 6, u32::from(edges));
    }

    #[must_use]
    pub fn trade_routes(&self) -> u8 {
        self.bits(38, 6) as u8
    }

    pub fn set_trade_routes(&mut self, edges: u8) {
        self.set_bits(38, 6, u32::from(edges));
    }

    /// Its ground type, counting the land ones then the sea's.
    #[must_use]
    pub fn ground(&self) -> Option<u8> {
        self.index(44, 7).map(|g| g as u8)
    }

    pub fn set_ground(&mut self, ground: Option<u8>) {
        self.set_index(44, 7, ground.map(u32::from));
    }

    #[must_use]
    pub fn attrition(&self) -> Option<u8> {
        self.index(51, 5).map(|a| a as u8)
    }

    pub fn set_attrition(&mut self, attrition: Option<u8>) {
        self.set_index(51, 5, attrition.map(u32::from));
    }

    #[must_use]
    pub fn climate(&self) -> Option<u8> {
        self.index(57, 7).map(|c| c as u8)
    }

    pub fn set_climate(&mut self, climate: Option<u8>) {
        self.set_index(57, 7, climate.map(u32::from));
    }

    #[must_use]
    pub fn restriction(&self) -> u8 {
        self.bits(64, 3) as u8
    }

    pub fn set_restriction(&mut self, level: u8) {
        self.set_bits(64, 3, u32::from(level));
    }

    /// The edges where another region starts.
    #[must_use]
    pub fn borders(&self) -> u8 {
        self.bits(122, 6) as u8
    }

    pub fn set_borders(&mut self, edges: u8) {
        self.set_bits(122, 6, u32::from(edges));
    }

    /// Land that is neither beach, cliff nor impassable.
    #[must_use]
    pub fn is_plain_land(&self) -> bool {
        self.terrain() == Terrain::Land && self.is_passable()
    }

    /// Sea a ship can be on, bridges left out.
    #[must_use]
    pub fn is_open_sea(&self) -> bool {
        self.is_sea() && !self.is_bridge() && self.is_passable()
    }
}

/// A `map.hex`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MapHex {
    pub major: u32,
    pub minor: u32,
    pub game: String,
    pub map: String,
    pub land_regions: Vec<String>,
    pub sea_regions: Vec<String>,
    pub land_grounds: Vec<String>,
    pub sea_grounds: Vec<String>,
    pub climates: Vec<String>,
    pub attritions: Vec<String>,

    /// The regions' colours in the editor; a list may be longer or shorter than its regions.
    pub land_colours: Vec<u32>,
    pub sea_colours: Vec<u32>,
    pub width: u32,
    pub height: u32,

    /// Row by row from the south.
    pub cells: Vec<Cell>,
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let (a, rest) = self.0.split_at_checked(n).ok_or("map.hex: ends too soon")?;
        self.0 = rest;
        Ok(a)
    }

    fn u32(&mut self) -> Result<u32, String> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn text(&mut self) -> Result<String, String> {
        let n = self.u32()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| "map.hex: a name is not ASCII".to_owned())
    }

    fn list<T>(&mut self, item: impl Fn(&mut Self) -> Result<T, String>) -> Result<Vec<T>, String> {
        let n = self.u32()?;
        (0..n).map(|_| item(self)).collect()
    }
}

impl MapHex {
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        let (body, crc) = bytes.split_last_chunk::<4>().ok_or("map.hex: ends too soon")?;
        if crc32(body) != u32::from_le_bytes(*crc) {
            return Err("map.hex: the checksum doesn't match".to_owned());
        }

        let mut r = Reader(body);
        let (major, minor) = (r.u32()?, r.u32()?);
        if minor != ATTILA_VERSION && minor != SMALL_CELLS_VERSION {
            return Err(format!("map.hex: version {minor:#x} is not Attila's"));
        }
        let mut m = Self { major, minor, game: r.text()?, map: r.text()?, ..Self::default() };
        for list in [&mut m.land_regions, &mut m.sea_regions, &mut m.land_grounds, &mut m.sea_grounds, &mut m.climates, &mut m.attritions] {
            *list = r.list(Reader::text)?;
        }
        m.land_colours = r.list(Reader::u32)?;
        m.sea_colours = r.list(Reader::u32)?;
        (m.width, m.height) = (r.u32()?, r.u32()?);
        let size = m.cell_size();
        if r.0.len() as u64 != u64::from(m.width) * u64::from(m.height) * size as u64 {
            return Err(format!("map.hex: {} bytes of cells for {} x {}", r.0.len(), m.width, m.height));
        }
        m.cells =
            r.0.chunks_exact(size)
                .map(|b| {
                    let mut c = Cell::default();
                    c.0[..size].copy_from_slice(b);
                    c
                })
                .collect();
        Ok(m)
    }

    #[must_use]
    pub fn write(&self) -> Vec<u8> {
        let size = self.cell_size();
        let mut out = Vec::with_capacity(self.cells.len() * size + 65536);
        let u32_to = |out: &mut Vec<u8>, v: u32| out.extend(v.to_le_bytes());
        let text_to = |out: &mut Vec<u8>, t: &str| {
            u32_to(out, t.len() as u32);
            out.extend(t.as_bytes());
        };
        u32_to(&mut out, self.major);
        u32_to(&mut out, self.minor);
        text_to(&mut out, &self.game);
        text_to(&mut out, &self.map);
        for list in [&self.land_regions, &self.sea_regions, &self.land_grounds, &self.sea_grounds, &self.climates, &self.attritions] {
            u32_to(&mut out, list.len() as u32);
            list.iter().for_each(|t| text_to(&mut out, t));
        }
        for list in [&self.land_colours, &self.sea_colours] {
            u32_to(&mut out, list.len() as u32);
            list.iter().for_each(|&v| u32_to(&mut out, v));
        }
        u32_to(&mut out, self.width);
        u32_to(&mut out, self.height);
        self.cells.iter().for_each(|c| out.extend(&c.0[..size]));
        let crc = crc32(&out);
        u32_to(&mut out, crc);
        out
    }

    fn cell_size(&self) -> usize {
        if self.minor == SMALL_CELLS_VERSION { 8 } else { 16 }
    }

    /// The regions, land then sea: what a cell's region counts in.
    pub fn regions(&self) -> impl Iterator<Item = &String> {
        self.land_regions.iter().chain(&self.sea_regions)
    }

    #[must_use]
    pub fn region_count(&self) -> usize {
        self.land_regions.len() + self.sea_regions.len()
    }

    /// The ground types, land then sea.
    pub fn grounds(&self) -> impl Iterator<Item = &String> {
        self.land_grounds.iter().chain(&self.sea_grounds)
    }

    /// Works the region borders' edges out again from the regions.
    pub fn update_borders(&mut self) {
        let grid = Grid { width: self.width, height: self.height };
        for h in 0..self.cells.len() {
            let around = grid.around(h);
            let other = |i: &usize| around[*i].is_some_and(|n| self.cells[n].region() != self.cells[h].region());
            let edges = (0..6).filter(other).fold(0, |e, i| e | 1 << i);
            self.cells[h].set_borders(edges);
        }
    }

    #[must_use]
    pub fn is_sea_ground(&self, ground: Option<u8>) -> bool {
        ground.is_some_and(|g| usize::from(g) >= self.land_grounds.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cells_fields_do_not_touch_each_other() {
        let mut c = Cell([0xFF; 16]);
        c.set_region(None);
        c.set_ground(None);
        c.set_borders(0);
        assert_eq!((c.region(), c.ground(), c.borders()), (None, None, 0));
        assert_eq!((c.roads(), c.rivers(), c.trade_routes(), c.restriction()), (63, 63, 63, 7));
        c.set_region(Some(300));
        c.set_ground(Some(15));
        c.set_borders(63);
        assert_eq!((c.region(), c.ground(), c.climate(), c.attrition()), (Some(300), Some(15), Some(126), Some(30)));
        c.set_region(Some(8190));
        c.set_ground(Some(126));
        assert_eq!(c.0, [0xFF; 16]);
    }

    #[test]
    fn a_file_comes_back_as_it_was() {
        let m = MapHex {
            minor: ATTILA_VERSION,
            game: "attila".into(),
            map: "m".into(),
            land_regions: vec!["a".into()],
            sea_colours: vec![7],
            width: 2,
            height: 1,
            cells: vec![Cell([1; 16]), Cell([9; 16])],
            ..MapHex::default()
        };
        let bytes = m.write();
        assert_eq!(MapHex::read(&bytes).as_ref(), Ok(&m));
        let mut bad = bytes;
        bad[10] ^= 1;
        assert!(MapHex::read(&bad).is_err());
    }
}
