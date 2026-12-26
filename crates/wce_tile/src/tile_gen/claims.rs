//! What each place of a generated tile is for (docs/plans/tile_generator.md, "Claims"): a coarse raster over the tile, each cell a set
//! of claims. A stage asks where it may go and marks what it took; the caps are measured on it, and the playability check reads it with
//! the heights.

/// A claim on a cell (a bit of its set).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Claim {
    /// The band along the tile's edges, held low and open to meet the neighbours.
    Edge = 1,
    Water = 2,
    Road = 4,
    Cliff = 8,
    Forest = 16,

    /// A height feature (a hill, a plateau...).
    Feature = 32,

    /// A building's footprint (the tile's own).
    Building = 64,

    /// Not the tile's: a cell of its rectangle outside its entry's mask (the neighbours' ground there).
    Outside = 128,
}

/// The raster: `cell` metres a side over the tile (x, z from its corner), each cell its claims.
#[derive(Clone, Debug, PartialEq)]
pub struct Claims {
    pub cell: f64,
    pub nx: usize,
    pub nz: usize,
    cells: Vec<u8>,

    /// How far each cell is from the nearest [`Claim::Outside`] (metres; infinite with none).
    outside: Vec<f32>,

    /// Where the tile's roads must leave it (x, z on its edges): its road links, in its entry's order.
    pub road_links: Vec<[f64; 2]>,

    /// Where the tile's rivers must leave it: its river links, in its entry's order.
    pub river_links: Vec<RiverLink>,

    /// The kit's rivers a rivers stage replaces (their water is claimed: the stage gives it back where its river does not run).
    pub old_rivers: Vec<OldRiver>,
}

/// A river link of the tile: where a river's end goes (x, z, a little past the edge), the way into the tile there, the water's
/// height at the link (the height map's units) and the river's full width there (metres).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RiverLink {
    pub at: [f64; 2],
    pub inward: [f64; 2],
    pub water: f64,
    pub width: f64,
}

/// A kit river: its points in order (x, z, half its width in metres, its water in the height map's units).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OldRiver {
    pub points: Vec<[f64; 4]>,
}

impl OldRiver {
    /// How far a place is inside the river's water (metres; negative outside it: how far past its bank), its half width between its
    /// points as far along as the place is.
    #[must_use]
    pub fn inside(&self, p: [f64; 2]) -> f64 {
        let mut best = f64::NEG_INFINITY;
        for w in self.points.windows(2) {
            let (a, b) = (w[0], w[1]);
            let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
            let len2 = dx * dx + dz * dz;
            let t = if len2 > 1e-12 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dz) / len2).clamp(0.0, 1.0) } else { 0.0 };
            let d = (p[0] - a[0] - dx * t).hypot(p[1] - a[1] - dz * t);
            best = best.max(a[2] + (b[2] - a[2]) * t - d);
        }

        if self.points.len() == 1 {
            let a = self.points[0];
            best = a[2] - (p[0] - a[0]).hypot(p[1] - a[1]);
        }

        best
    }
}

/// The raster's cell size (metres).
pub const CELL_M: f64 = 2.0;

impl Claims {
    /// An empty raster over a tile of `extent` metres, its cells within `edge_band` of the edges claimed [`Claim::Edge`].
    #[must_use]
    pub fn new(extent: (f64, f64), edge_band: f64) -> Self {
        let (nx, nz) = (((extent.0 / CELL_M).ceil() as usize).max(1), ((extent.1 / CELL_M).ceil() as usize).max(1));
        let mut c = Self {
            cell: CELL_M,
            nx,
            nz,
            cells: vec![0; nx * nz],
            outside: vec![f32::INFINITY; nx * nz],
            road_links: vec![],
            river_links: vec![],
            old_rivers: vec![],
        };
        for j in 0..nz {
            for i in 0..nx {
                let [x, z] = c.centre(i, j);
                if x.min(z).min(extent.0 - x).min(extent.1 - z) < edge_band {
                    c.cells[j * nx + i] |= Claim::Edge as u8;
                }
            }
        }

        c
    }

    /// Claims [`Claim::Outside`] the cells whose middle `outside` takes (a masked tile's cells not in its mask), and [`Claim::Edge`]
    /// those within `edge_band` of them: the tile's edge runs round its mask.
    pub fn mask_out(&mut self, outside: impl Fn([f64; 2]) -> bool, edge_band: f64) {
        self.mark_where(Claim::Outside, outside);
        self.outside = self.distance_to(&[Claim::Outside]);
        for (c, &d) in self.cells.iter_mut().zip(&self.outside) {
            if f64::from(d) < edge_band {
                *c |= Claim::Edge as u8;
            }
        }
    }

    /// How far a place on a tile of `extent` metres is from its edge: from the rectangle's sides, or from its mask's outline when
    /// nearer (0 outside it).
    #[must_use]
    pub fn edge_distance(&self, x: f64, z: f64, extent: (f64, f64)) -> f64 {
        let d = x.min(z).min(extent.0 - x).min(extent.1 - z);
        match self.cell_at(x, z) {
            Some(c) => d.min(f64::from(self.outside[c])),
            None => d,
        }
    }

    /// A cell's middle (x, z).
    #[must_use]
    pub fn centre(&self, i: usize, j: usize) -> [f64; 2] {
        [(i as f64 + 0.5) * self.cell, (j as f64 + 0.5) * self.cell]
    }

    /// The cell at a place, None off the raster.
    #[must_use]
    pub fn cell_at(&self, x: f64, z: f64) -> Option<usize> {
        let (i, j) = ((x / self.cell).floor(), (z / self.cell).floor());
        (i >= 0.0 && j >= 0.0 && (i as usize) < self.nx && (j as usize) < self.nz).then(|| j as usize * self.nx + i as usize)
    }

    /// Whether a place has a claim (off the raster: no).
    #[must_use]
    pub fn has(&self, x: f64, z: f64, claim: Claim) -> bool {
        self.cell_at(x, z).is_some_and(|c| self.cells[c] & claim as u8 != 0)
    }

    /// Whether a place has none of a set of claims.
    #[must_use]
    pub fn free_of(&self, x: f64, z: f64, claims: &[Claim]) -> bool {
        self.cell_at(x, z).is_none_or(|c| claims.iter().all(|&k| self.cells[c] & k as u8 == 0))
    }

    /// Marks a cell (by index).
    pub fn mark(&mut self, cell: usize, claim: Claim) {
        if let Some(c) = self.cells.get_mut(cell) {
            *c |= claim as u8;
        }
    }

    /// Takes a claim off a cell (by index).
    pub fn unmark(&mut self, cell: usize, claim: Claim) {
        if let Some(c) = self.cells.get_mut(cell) {
            *c &= !(claim as u8);
        }
    }

    /// Whether a cell has a claim.
    #[must_use]
    pub fn cell_has(&self, cell: usize, claim: Claim) -> bool {
        self.cells.get(cell).is_some_and(|&c| c & claim as u8 != 0)
    }

    /// Marks every cell whose middle `inside` takes.
    pub fn mark_where(&mut self, claim: Claim, inside: impl Fn([f64; 2]) -> bool) -> Vec<usize> {
        let mut marked = vec![];
        for j in 0..self.nz {
            for i in 0..self.nx {
                if inside(self.centre(i, j)) {
                    self.cells[j * self.nx + i] |= claim as u8;
                    marked.push(j * self.nx + i);
                }
            }
        }

        marked
    }

    /// How far each cell is from the nearest with any of a set of claims (metres; 8-way chamfer distances), infinite with none.
    #[must_use]
    pub fn distance_to(&self, claims: &[Claim]) -> Vec<f32> {
        let mask = claims.iter().fold(0u8, |m, &c| m | c as u8);
        let mut d = self.cells.iter().map(|&c| if c & mask != 0 { 0.0 } else { f32::INFINITY }).collect::<Vec<f32>>();
        let (nx, nz) = (self.nx as isize, self.nz as isize);
        let (a, b) = (self.cell as f32, self.cell as f32 * std::f32::consts::SQRT_2);
        let pass = |d: &mut Vec<f32>, cells: &mut dyn Iterator<Item = (isize, isize)>, steps: [(isize, isize, f32); 4]| {
            for (i, j) in cells {
                let at = (j * nx + i) as usize;
                for (di, dj, cost) in steps {
                    let (u, v) = (i + di, j + dj);
                    if u >= 0 && v >= 0 && u < nx && v < nz {
                        let n = d[(v * nx + u) as usize] + cost;
                        if n < d[at] {
                            d[at] = n;
                        }
                    }
                }
            }
        };
        pass(&mut d, &mut (0..nz).flat_map(|j| (0..nx).map(move |i| (i, j))), [(-1, 0, a), (0, -1, a), (-1, -1, b), (1, -1, b)]);
        pass(&mut d, &mut (0..nz).rev().flat_map(|j| (0..nx).rev().map(move |i| (i, j))), [(1, 0, a), (0, 1, a), (1, 1, b), (-1, 1, b)]);
        d
    }

    /// The share of the tile's cells with a claim (0 to 1).
    #[must_use]
    pub fn share(&self, claim: Claim) -> f64 {
        self.cells.iter().filter(|&&c| c & claim as u8 != 0).count() as f64 / self.cells.len() as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_edge_band_is_claimed_and_marks_add_up() {
        let mut c = Claims::new((100.0, 60.0), 10.0);
        assert_eq!((c.nx, c.nz), (50, 30));
        assert!(c.has(1.0, 30.0, Claim::Edge) && c.has(50.0, 59.0, Claim::Edge) && !c.has(50.0, 30.0, Claim::Edge));
        let inner = (80.0 * 40.0) / (100.0 * 60.0);
        assert!((c.share(Claim::Edge) - (1.0 - inner)).abs() < 1e-9);
        let n = c.mark_where(Claim::Forest, |p| p[0] < 20.0).len();
        assert_eq!(n, 10 * 30);
        assert!((c.share(Claim::Forest) - 0.2).abs() < 1e-9);
        assert!(c.free_of(50.0, 30.0, &[Claim::Forest, Claim::Edge]) && !c.free_of(5.0, 30.0, &[Claim::Forest]));
        assert!(c.cell_at(-1.0, 3.0).is_none() && c.free_of(-1.0, 3.0, &[Claim::Edge]));
        c.mark(0, Claim::Water);
        assert!(c.has(0.5, 0.5, Claim::Water));
        let d = c.distance_to(&[Claim::Water]);
        assert_eq!(d[0], 0.0);
        assert!((d[3] - 6.0).abs() < 1e-4 && (d[c.nx + 1] - 2.0 * std::f32::consts::SQRT_2).abs() < 1e-4);
        assert!(c.distance_to(&[Claim::Road]).iter().all(|v| v.is_infinite()));
    }

    #[test]
    fn a_masked_tile_has_its_edge_round_its_mask() {
        let mut c = Claims::new((256.0, 256.0), 20.0);
        assert_eq!(c.edge_distance(128.0, 128.0, (256.0, 256.0)), 128.0);
        // The right half is the neighbours'.
        c.mask_out(|p| p[0] > 128.0, 20.0);
        assert!(c.has(200.0, 128.0, Claim::Outside) && !c.has(100.0, 128.0, Claim::Outside));
        assert!(c.has(120.0, 128.0, Claim::Edge) && !c.has(100.0, 128.0, Claim::Edge));
        assert!((c.edge_distance(100.0, 128.0, (256.0, 256.0)) - 28.0).abs() < 2.5);
        assert_eq!(c.edge_distance(200.0, 128.0, (256.0, 256.0)), 0.0);
    }
}
