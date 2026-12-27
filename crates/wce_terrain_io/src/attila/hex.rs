//! A campaign map's hex grid over its world, as RPFM's `MapScale` has it: raw units 6 a column and 8 a row, odd columns half a row up,
//! scaled to the world's size; x east, y north. The game's own single-precision grid, which its borders and trade routes are fitted on,
//! is [`super::border_fit::Grid`].

use rpfm_lib::files::esf::{NodeType, RecordNode};

use super::border_fit::neighbours;
use super::esf::{self, MAP_DATA, u32_of};

/// Raw map units a cell, across and down; raw units past the world's origin.
pub(crate) const CELL_RAW_WIDTH: f64 = 6.0;
pub(crate) const CELL_RAW_HEIGHT: f64 = 8.0;
const RAW_OFFSET: f64 = 4.0;

/// A map's hex grid.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HexGrid {
    /// Columns and rows.
    pub w: u32,
    pub h: u32,

    /// The world's size (x east, y north).
    pub world: (f64, f64),
}

impl HexGrid {
    /// From a `map_data.esf`'s `REGIONS_DATA`: its second `Coord2d` the world's size, `HEX_MAP_DATA`'s first two numbers the grid's.
    pub(crate) fn read(regions_data: &RecordNode) -> Result<Self, String> {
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
            .ok_or_else(|| format!("{MAP_DATA}: no world size"))?;
        let size: Vec<u32> = esf::hex_map_data(regions_data)
            .and_then(|h| h.children().first())
            .map(|g| g.iter().filter_map(u32_of).take(2).collect())
            .unwrap_or_default();
        let [w, h] = size[..] else { return Err(format!("{MAP_DATA}: no hex grid")) };
        Ok(Self { w, h, world })
    }

    /// World units a raw unit, across and down.
    #[must_use]
    pub fn scale(&self) -> (f64, f64) {
        let raw_w = f64::from(self.w.saturating_sub(1)) * CELL_RAW_WIDTH;
        let raw_h = f64::from(self.h) * CELL_RAW_HEIGHT + CELL_RAW_HEIGHT / 2.0;
        (self.world.0 / raw_w, self.world.1 / raw_h)
    }

    /// A cell's centre in world units (RPFM's `world_position`: raw = world / scale + 4, a hex 8 raw units across, so its centre is the
    /// raw origin of its column and row, 4 in).
    #[must_use]
    pub fn centre(&self, (c, r): (u32, u32)) -> (f64, f64) {
        let (sx, sy) = self.scale();
        let x = f64::from(c) * CELL_RAW_WIDTH * sx;
        let y = f64::from(r) * CELL_RAW_HEIGHT * sy + if c % 2 == 1 { CELL_RAW_HEIGHT / 2.0 * sy } else { 0.0 };
        (x, y)
    }

    /// The cell at a world position, as the game finds it (RPFM's `MapScale::cell_at`): a hex is wider than its column, so in a column's
    /// first third the positions beyond its slanted edges belong to the previous column's cells.
    #[must_use]
    pub fn cell_at(&self, x: f64, y: f64) -> Option<(u32, u32)> {
        let (sx, sy) = self.scale();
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

/// A cell's neighbour in the game's direction `i` (0 to 5, fn 0x10a67bc0: bit 1 << i), clockwise from the next row; none past the
/// grid's south or west edge.
pub(crate) fn neighbour((c, r): (u16, u16), i: u32) -> Option<(u16, u16)> {
    let (c, r) = neighbours((i32::from(c), i32::from(r)))[i as usize % 6];
    Some((u16::try_from(c).ok()?, u16::try_from(r).ok()?))
}
