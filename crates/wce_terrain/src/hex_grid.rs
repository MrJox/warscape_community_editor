//! The hexes' neighbours and places in the world as the Assembly Kit's map data builder works them out: the order of the neighbours
//! decides the order of the lists in `map_data.esf`, and the single-precision steps its bounds, so both are part of the format.
//!
//! Ported from CAIME's `MapDataGrid` and `MapDataGeometry` (see THIRD_PARTY.md).

/// A grid of hexes, row by row from the south; flat-topped, odd columns half a row up.
#[derive(Clone, Copy, Debug)]
pub struct Grid {
    pub width: u32,
    pub height: u32,
}

/// The builder's order: the columns east and west, north, south, then the diagonals.
const EVEN: [(i32, i32); 6] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, -1), (-1, -1)];
const ODD: [(i32, i32); 6] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, 1)];

/// Clockwise from the north: an edge mask's bits, and the order the town slots are walked in.
const EVEN_AROUND: [(i32, i32); 6] = [(0, 1), (1, 0), (1, -1), (0, -1), (-1, -1), (-1, 0)];
const ODD_AROUND: [(i32, i32); 6] = [(0, 1), (1, 1), (1, 0), (0, -1), (-1, 0), (-1, 1)];

impl Grid {
    #[must_use]
    pub fn count(&self) -> usize {
        self.width as usize * self.height as usize
    }

    #[must_use]
    pub fn column(&self, hex: usize) -> u32 {
        (hex % self.width as usize) as u32
    }

    #[must_use]
    pub fn row(&self, hex: usize) -> u32 {
        (hex / self.width as usize) as u32
    }

    #[must_use]
    pub fn at(&self, column: u32, row: u32) -> usize {
        row as usize * self.width as usize + column as usize
    }

    fn step(&self, hex: usize, (dc, dr): (i32, i32)) -> Option<usize> {
        let c = self.column(hex).checked_add_signed(dc).filter(|&c| c < self.width)?;
        let r = self.row(hex).checked_add_signed(dr).filter(|&r| r < self.height)?;
        Some(self.at(c, r))
    }

    /// A hex's neighbours in the builder's order, `None` past the map's edge.
    #[must_use]
    pub fn neighbours(&self, hex: usize) -> [Option<usize>; 6] {
        let steps = if self.column(hex) % 2 == 1 { ODD } else { EVEN };
        steps.map(|s| self.step(hex, s))
    }

    /// Clockwise from the north, as the edge masks' bits.
    #[must_use]
    pub fn around(&self, hex: usize) -> [Option<usize>; 6] {
        let steps = if self.column(hex) % 2 == 1 { ODD_AROUND } else { EVEN_AROUND };
        steps.map(|s| self.step(hex, s))
    }

    /// How many steps two hexes are apart.
    #[must_use]
    pub fn distance(&self, a: usize, b: usize) -> u32 {
        // In half rows: a step to another column goes up or down one of them, a step along a column two.
        let height = |h: usize| 2 * self.row(h) + self.column(h) % 2;
        let columns = self.column(a).abs_diff(self.column(b));
        columns + height(a).abs_diff(height(b)).saturating_sub(columns) / 2
    }

    /// Where `hex` is once the hexes are shifted so that `from` is at `to`; none off the map.
    #[must_use]
    pub fn shifted(&self, hex: usize, from: usize, to: usize) -> Option<usize> {
        // By the columns and the rows that go up to the east, both straight lines of hexes.
        let place = |h: usize| (i64::from(self.column(h)), i64::from(self.row(h)) - i64::from(self.column(h) / 2));
        let (h, a, b) = (place(hex), place(from), place(to));
        let c = h.0 + b.0 - a.0;
        let r = h.1 + b.1 - a.1 + c.div_euclid(2);
        let (c, r) = (u32::try_from(c).ok()?, u32::try_from(r).ok()?);
        (c < self.width && r < self.height).then(|| self.at(c, r))
    }

    /// Every hex column by column, each from the south.
    pub fn by_column(self) -> impl Iterator<Item = usize> {
        (0..self.width).flat_map(move |c| (0..self.height).map(move |r| self.at(c, r)))
    }
}

/// A rectangle of hexes, both ends in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HexRect {
    pub min: (u32, u32),
    pub max: (u32, u32),
}

impl HexRect {
    pub const NONE: Self = Self { min: (u32::MAX, u32::MAX), max: (0, 0) };

    pub fn add(&mut self, (c, r): (u32, u32)) {
        self.min = (self.min.0.min(c), self.min.1.min(r));
        self.max = (self.max.0.max(c), self.max.1.max(r));
    }
}

/// Where the hexes lie: column 0's centres on x = 0, the last one's on the playable area's `maxx`.
#[derive(Clone, Copy, Debug)]
pub struct Geometry {
    radius: f32,
    column: f32,
    row: f32,
    half_row: f32,

    /// The world's far corner.
    pub max: (f32, f32),
}

impl Geometry {
    #[must_use]
    pub fn new(max_x: f32, grid: Grid) -> Self {
        let radius = max_x / ((grid.width.saturating_sub(1)) as f32 * 1.5);
        let row = 3f32.sqrt() * radius;
        Self { radius, column: 1.5 * radius, row, half_row: row / 2.0, max: (max_x, (grid.height as f32 + 0.5) * row) }
    }

    #[must_use]
    pub fn centre(&self, (c, r): (u32, u32)) -> (f32, f32) {
        let y = r as f32 * self.row;
        (c as f32 * self.column, if c % 2 == 1 { y + self.half_row } else { y })
    }

    /// The world rectangle around a rectangle of hexes: from the even columns' bottom edge to the odd ones' top, when it has them.
    #[must_use]
    pub fn bounds(&self, r: &HexRect) -> [(f32, f32); 2] {
        let one = r.min.0 == r.max.0;
        let (even, odd) = (!one || r.min.0.is_multiple_of(2), !one || r.min.0 % 2 == 1);
        let bottom = r.min.1 as f32 * self.row;
        let top = r.max.1 as f32 * self.row;
        [
            (
                r.min.0 as f32 * self.column - self.radius,
                if even { bottom - self.half_row } else { bottom + self.half_row - self.half_row },
            ),
            (r.max.0 as f32 * self.column + self.radius, if odd { top + self.half_row + self.half_row } else { top + self.half_row }),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shape_shifted_keeps_its_neighbours() {
        let g = Grid { width: 20, height: 20 };
        let from = g.at(5, 5);
        for to in [g.at(8, 9), g.at(7, 3), g.at(12, 12), g.at(5, 6)] {
            let moved = g.around(from).map(|n| g.shifted(n.unwrap(), from, to));
            assert_eq!(moved, g.around(to));
        }
        assert_eq!(g.shifted(g.at(0, 0), from, g.at(4, 5)), None);
    }
}
