//! What a map's hexes are to the campaign's pathfinder: what one can stand on, the cliffs a bridge ends at, the hexes around each.
//!
//! Ported from CAIME's `Hex` and `SearchGrid` (see THIRD_PARTY.md).

use super::grid::Grid;
use super::map_hex::{Cell, MapHex, Terrain};

/// No hex: past the map's edge.
pub const NONE: u32 = u32::MAX;

/// A hex's kind in `pathfinding.ppd`; the values are the file's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    Land = 0,
    Sea = 1,

    /// A cliff too.
    Impassable = 2,
    Beach = 3,

    /// Land beside a bridge.
    BridgeCliff = 5,
    River = 6,
}

/// The hexes, with what the builders ask of them most worked out once.
pub struct Ground<'a> {
    pub hex: &'a MapHex,
    pub cells: &'a [Cell],
    pub grid: Grid,

    /// Clockwise from the north, as the edge masks' bits; [`NONE`] past the edge.
    pub around: Vec<[u32; 6]>,

    /// Land (a beach too) beside a bridge.
    pub bridge_cliff: Vec<bool>,

    /// Every hex's region.
    pub regions: Vec<u32>,
}

impl<'a> Ground<'a> {
    /// # Errors
    ///
    /// A hex without a region.
    pub fn new(hex: &'a MapHex) -> Result<Self, String> {
        let grid = Grid { width: hex.width, height: hex.height };
        let cells = &hex.cells;
        let around: Vec<[u32; 6]> = (0..cells.len()).map(|h| grid.around(h).map(|n| n.map_or(NONE, |n| n as u32))).collect();
        let bridge = |n: &u32| cells.get(*n as usize).is_some_and(|c| c.is_sea() && c.is_bridge());
        let bridge_cliff = cells.iter().zip(&around).map(|(c, a)| !c.is_sea() && a.iter().any(bridge)).collect();
        let count = hex.region_count() as u32;
        let region = |c: &Cell| c.region().filter(|&r| r < count).ok_or_else(|| "a hex has no region: every hex needs one".to_owned());
        let regions = cells.iter().map(region).collect::<Result<_, _>>()?;
        Ok(Self { hex, cells, grid, around, bridge_cliff, regions })
    }

    #[must_use]
    pub fn count(&self) -> usize {
        self.cells.len()
    }

    /// The hexes around one, with the direction of each.
    pub fn neighbours(&self, h: usize) -> impl Iterator<Item = (usize, usize)> + use<> {
        self.around[h].into_iter().enumerate().filter(|n| n.1 != NONE).map(|(d, n)| (d, n as usize))
    }

    #[must_use]
    pub fn passable_land(&self, h: usize) -> bool {
        self.cells[h].is_passable() && !self.cells[h].is_sea()
    }

    #[must_use]
    pub fn passable_sea(&self, h: usize) -> bool {
        self.cells[h].is_passable() && self.cells[h].is_sea()
    }

    /// A beach or a cliff.
    #[must_use]
    pub fn coast(&self, h: usize) -> bool {
        matches!(self.cells[h].terrain(), Terrain::Beach | Terrain::Cliff)
    }

    #[must_use]
    pub fn cliff(&self, h: usize) -> bool {
        self.cells[h].terrain() == Terrain::Cliff
    }

    /// Passable and no cliff: a hex units stand on and leave to any side.
    #[must_use]
    pub fn open(&self, h: usize) -> bool {
        self.cells[h].is_passable() && !self.cliff(h)
    }

    #[must_use]
    pub fn kind(&self, h: usize) -> Kind {
        kind_of(&self.cells[h], || self.bridge_cliff[h])
    }
}

/// A hex's kind, of a map without its [`Ground`].
#[must_use]
pub fn kind(cells: &[Cell], grid: Grid, h: usize) -> Kind {
    let bridge = |n: usize| cells[n].is_sea() && cells[n].is_bridge();
    kind_of(&cells[h], || !cells[h].is_sea() && grid.around(h).into_iter().flatten().any(bridge))
}

fn kind_of(c: &Cell, beside_bridge: impl FnOnce() -> bool) -> Kind {
    match c.terrain() {
        _ if !c.is_passable() => Kind::Impassable,
        _ if beside_bridge() => Kind::BridgeCliff,
        _ if c.rivers() != 0 => Kind::River,
        Terrain::Cliff => Kind::Impassable,
        Terrain::Beach => Kind::Beach,
        Terrain::Sea => Kind::Sea,
        Terrain::Land => Kind::Land,
    }
}

/// The direction opposite one.
#[must_use]
pub fn opposite(direction: usize) -> usize {
    (direction + 3) % 6
}
