//! A painted biome area's strength (docs/plans/biome_painting.md): how much of the biome a place is, painted with a soft brush, on a grid
//! of [`CELL`] metres over the world. It is kept on the area's polygon ([`MASK_ATTR`]), whose outline runs round all of it: TEd, BOB and
//! the generated trees only see the polygon, and an area without one is the polygon with its edge band, as it always was.
//!
//! A mask is one of two kinds:
//!
//! - a **density** (what the brush paints): how many times the biome's own density a place has, up to [`MOST_DENSITY`]. Each stroke is a
//!   pass ([`Pass`]) that adds to it, so more passes fill the gaps the first ones left; the biome's edge band runs along the border of what
//!   is painted ([`StrengthMask::depths`]).
//! - a **cover** (areas painted before 2026-12-29, and polygons softened): from the outside in, the **fringe** (up to [`FRINGE`]) thins
//!   the biome out to nothing, trees before bushes; past it the biome's own edge band goes from its boundary's values to its inside's
//!   (`layers::Band`), at full strength. So a polygon made a mask ([`StrengthMask::from_polygon`]) holds what it held. Painting on one
//!   makes it a density ([`StrengthMask::to_density`]).

use crate::biomes::{StrokeCells, boundary_distance, cells_outline, inside};
use crate::layers::{Here, Region};

/// The attribute a painted area's strength is in ([`StrengthMask::encode`]).
pub const MASK_ATTR: &str = "wce_biome_mask";

/// The attribute of an area whose contents were made objects of the tile ("1"): nothing is generated in it, its textures stay.
pub const OBJECTS_ATTR: &str = "wce_biome_objects";

/// The grid's cell, metres.
pub const CELL: f32 = 2.0;

/// A cover's levels: 0 (none) to this (all of it).
pub const FULL: u8 = 31;

/// A density's level for the biome's own density; its levels go up to 255, [`MOST_DENSITY`] times that.
const DENSITY_FULL: u8 = 85;

/// The most a place's density can be painted to, times the biome's own.
pub const MOST_DENSITY: f32 = 3.0;

/// The strength where the biome's edge band starts; under it the biome thins out to nothing.
pub const FRINGE: f32 = 0.35;

/// The side of a block, cells: what a painted area's contents are made by, so that a stroke remakes only the blocks it reaches.
const BLOCK: i32 = 24;

/// The most cells a side.
const MOST: i32 = 2048;

/// Cells the outline runs outside the painted ones: past where the strength ends between cells, and what simplifying it cuts off.
const MARGIN: usize = 2;

/// How far a moved outline's points may be from where the painted ones went (metres) for the strength to follow them.
const TOLERANCE: f32 = 0.3;

/// A soft brush's dabs: `softness` of the radius (0..1) is falloff, `strength` (0..1) the share of the biome's density a pass adds; or
/// takes away (at 1: all there is).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Brush {
    pub radius: f32,
    pub softness: f32,
    pub strength: f32,
    pub erase: bool,
}

impl Brush {
    /// What it reaches going `from` .. `to` (metres; x0, z0, x1, z1).
    fn rect(&self, from: (f32, f32), to: (f32, f32)) -> [f32; 4] {
        let r = self.radius;
        [from.0.min(to.0) - r, from.1.min(to.1) - r, from.0.max(to.0) + r, from.1.max(to.1) + r]
    }

    /// How much of the brush a place `d` metres from its middle gets.
    fn at(&self, d: f32) -> f32 {
        let soft = self.softness.clamp(0.0, 1.0) * self.radius;
        if d >= self.radius {
            return 0.0;
        }

        let t = if soft <= 0.0 { 1.0 } else { ((self.radius - d) / soft).clamp(0.0, 1.0) };
        t * t * (3.0 - 2.0 * t) * self.strength.clamp(0.0, 1.0)
    }
}

/// The strength over a grid whose first cell is `(i0, j0)` ([`CELL`]s from the world's origin, x and z), `nx` x `nz` cells row by row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StrengthMask {
    /// The level of a strength of 1: [`FULL`] (a cover) or [`DENSITY_FULL`] (a density).
    full: u8,
    i0: i32,
    j0: i32,
    nx: i32,
    nz: i32,
    values: Vec<u8>,
}

impl Default for StrengthMask {
    /// A density, nothing painted.
    fn default() -> Self {
        Self::empty(DENSITY_FULL)
    }
}

impl StrengthMask {
    fn empty(full: u8) -> Self {
        Self { full, i0: 0, j0: 0, nx: 0, nz: 0, values: vec![] }
    }

    /// Whether it is a density (else a cover).
    #[must_use]
    pub fn is_density(&self) -> bool {
        self.full == DENSITY_FULL
    }

    /// A strength as a level.
    fn level(&self, v: f32) -> u8 {
        let most = if self.is_density() { u8::MAX } else { FULL };
        (v * f32::from(self.full)).round().clamp(0.0, f32::from(most)) as u8
    }

    /// What painting on it starts from: a cover's fringe a density going to nothing, all inside it the biome's own.
    #[must_use]
    pub fn to_density(&self) -> Self {
        if self.is_density() {
            return self.clone();
        }

        let mut out = Self { full: DENSITY_FULL, ..self.clone() };
        out.values = self.values.iter().map(|&v| out.level((f32::from(v) / f32::from(FULL) / FRINGE).min(1.0))).collect();

        out
    }

    /// A density as the cover its textures go by: all of it where the biome has its own density or more, `edge` metres in from the border.
    #[must_use]
    pub fn to_cover(&self, edge: f32) -> Self {
        if !self.is_density() {
            return self.clone();
        }

        let mut out = Self { full: FULL, ..self.clone() };
        let depths = self.depths(None, edge);
        for j in 0..self.nz {
            for i in 0..self.nx {
                let (x, z) = Self::centre(self.i0 + i, self.j0 + j);
                let t = if edge <= 0.0 { 1.0 } else { (depths.at(x, z) / edge).min(1.0) };
                let k = (j * self.nx + i) as usize;
                out.values[k] = out.level((f32::from(self.values[k]) / f32::from(self.full)).min(FRINGE + (1.0 - FRINGE) * t));
            }
        }

        out
    }

    /// How far (metres, up to a little over `most`) each place is from where nothing is painted; `within`: only in that square.
    fn depths(&self, within: Option<[f32; 4]>, most: f32) -> Depths {
        // A cell more than asked for, for the places between cells.
        let r = (most.max(0.0) / CELL).ceil() as i32 + 1;
        let (mut i0, mut j0, mut i1, mut j1) = (self.i0 - 1, self.j0 - 1, self.i0 + self.nx + 1, self.j0 + self.nz + 1);
        if let Some(w) = within {
            let w = w.map(|v| (v / CELL).floor() as i32);
            (i0, j0, i1, j1) = (i0.max(w[0] - 1), j0.max(w[1] - 1), i1.min(w[2] + 2), j1.min(w[3] + 2));
        }

        let (nx, nz) = ((i1 - i0).max(0), (j1 - j0).max(0));
        // Down and up each column (`r` more columns either side): how far the nearest unpainted cell in it is.
        let wide = nx + 2 * r;
        let mut column = vec![r; (wide * nz) as usize];
        for a in 0..wide {
            let empty = |j: i32| self.cell(i0 - r + a - self.i0, j - self.j0) == 0.0;
            let mut d = r;
            for j in j0 - r..j1 {
                d = if empty(j) { 0 } else { (d + 1).min(r) };
                if j >= j0 {
                    column[((j - j0) * wide + a) as usize] = d;
                }
            }

            d = r;
            for j in (j0..j1 + r).rev() {
                d = if empty(j) { 0 } else { (d + 1).min(r) };
                if j < j1 {
                    let v = &mut column[((j - j0) * wide + a) as usize];
                    *v = d.min(*v);
                }
            }
        }

        let mut values = Vec::with_capacity((nx * nz) as usize);
        for j in 0..nz {
            for i in 0..nx {
                let row = &column[(j * wide + i) as usize..=(j * wide + i + 2 * r) as usize];
                let near = row.iter().zip(-r..).map(|(&d, k)| d * d + k * k).min().unwrap_or(0);
                values.push((near.min(r * r) as f32).sqrt() * CELL);
            }
        }

        Depths { i0, j0, nx, nz, values }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.values.iter().all(|&v| v == 0)
    }

    /// An area's polygon as a mask: all the biome inside past its `edge` band, none outside past a `fringe` (metres; 0: it ends at the
    /// polygon, as a polygon's does).
    #[must_use]
    pub fn from_polygon(points: &[(f32, f32)], edge: f32, fringe: f32) -> Self {
        let mut out = Self::empty(FULL);
        let Some([x0, z0, x1, z1]) = crate::layers::Area(points).bounds(fringe).filter(|_| points.len() >= 3) else { return out };
        out.cover([x0, z0, x1, z1]);
        out.fill(|x, z| {
            let d = boundary_distance(points, x, z);
            if !inside(points, x, z) {
                return if d < fringe { FRINGE * (1.0 - d / fringe) } else { 0.0 };
            }

            let t = if edge <= 0.0 { 1.0 } else { (d / edge).min(1.0) };
            FRINGE + (1.0 - FRINGE) * t
        });
        out
    }

    fn fill(&mut self, f: impl Fn(f32, f32) -> f32) {
        for j in 0..self.nz {
            for i in 0..self.nx {
                let (x, z) = Self::centre(self.i0 + i, self.j0 + j);
                self.values[(j * self.nx + i) as usize] = self.level(f(x, z));
            }
        }
    }

    fn centre(i: i32, j: i32) -> (f32, f32) {
        ((i as f32 + 0.5) * CELL, (j as f32 + 0.5) * CELL)
    }

    /// Makes the grid reach over `[x0, z0, x1, z1]` (metres).
    fn cover(&mut self, r: [f32; 4]) {
        let lo = |v: f32| (v / CELL).floor() as i32 - 1;
        let hi = |v: f32| (v / CELL).ceil() as i32 + 1;
        let (mut i0, mut j0, mut i1, mut j1) = (lo(r[0]), lo(r[1]), hi(r[2]), hi(r[3]));
        if !self.values.is_empty() {
            (i0, j0) = (i0.min(self.i0), j0.min(self.j0));
            (i1, j1) = (i1.max(self.i0 + self.nx), j1.max(self.j0 + self.nz));
        }

        let (nx, nz) = ((i1 - i0).min(MOST), (j1 - j0).min(MOST));
        if (i0, j0, nx, nz) == (self.i0, self.j0, self.nx, self.nz) {
            return;
        }

        let mut values = vec![0; (nx * nz) as usize];
        for j in 0..self.nz {
            for i in 0..self.nx {
                let (a, b) = (self.i0 + i - i0, self.j0 + j - j0);
                if a < nx && b < nz {
                    values[(b * nx + a) as usize] = self.values[(j * self.nx + i) as usize];
                }
            }
        }

        *self = Self { full: self.full, i0, j0, nx, nz, values };
    }

    /// The cells within the brush going `from` .. `to`, each with how much of the brush it gets.
    fn brushed(&self, from: (f32, f32), to: (f32, f32), brush: &Brush, mut each: impl FnMut(usize, f32)) {
        let rect = brush.rect(from, to).map(|v| v / CELL);
        let (i0, i1) = ((rect[0].floor() as i32 - self.i0).max(0), (rect[2].ceil() as i32 - self.i0).min(self.nx));
        let (j0, j1) = ((rect[1].floor() as i32 - self.j0).max(0), (rect[3].ceil() as i32 - self.j0).min(self.nz));
        let (dx, dz) = (to.0 - from.0, to.1 - from.1);
        let len2 = dx * dx + dz * dz;
        for j in j0..j1 {
            for i in i0..i1 {
                let (x, z) = Self::centre(self.i0 + i, self.j0 + j);
                let t = if len2 <= 0.0 { 0.0 } else { (((x - from.0) * dx + (z - from.1) * dz) / len2).clamp(0.0, 1.0) };
                let w = brush.at((x - from.0 - dx * t).hypot(z - from.1 - dz * t));
                if w > 0.0 {
                    each((j * self.nx + i) as usize, w);
                }
            }
        }
    }

    fn cell(&self, i: i32, j: i32) -> f32 {
        if i < 0 || j < 0 || i >= self.nx || j >= self.nz { 0.0 } else { f32::from(self.values[(j * self.nx + i) as usize]) }
    }

    /// The strength at a place (metres), smoothly between the cells: a cover's 0 to 1, a density's 0 to [`MOST_DENSITY`].
    #[must_use]
    pub fn at(&self, x: f32, z: f32) -> f32 {
        between(x / CELL - 0.5 - self.i0 as f32, z / CELL - 0.5 - self.j0 as f32, |i, j| self.cell(i, j)) / f32::from(self.full)
    }

    /// Where it is over 0 (metres; x0, z0, x1, z1), out to where it ends.
    #[must_use]
    pub fn bounds(&self) -> Option<[f32; 4]> {
        let mut out: Option<[i32; 4]> = None;
        for (k, _) in self.values.iter().enumerate().filter(|&(_, &v)| v != 0) {
            let (i, j) = (k as i32 % self.nx + self.i0, k as i32 / self.nx + self.j0);
            out = Some(out.map_or([i, j, i, j], |o| [o[0].min(i), o[1].min(j), o[2].max(i), o[3].max(j)]));
        }

        out.map(|[a, b, c, d]| [(a as f32 - 0.5) * CELL, (b as f32 - 0.5) * CELL, (c as f32 + 1.5) * CELL, (d as f32 + 1.5) * CELL])
    }

    /// Where it differs from `other` (metres; x0, z0, x1, z1); none: nowhere.
    #[must_use]
    pub fn changed(&self, other: &Self) -> Option<[f32; 4]> {
        let (i0, j0) = (self.i0.min(other.i0), self.j0.min(other.j0));
        let (i1, j1) = ((self.i0 + self.nx).max(other.i0 + other.nx), (self.j0 + self.nz).max(other.j0 + other.nz));
        let mut out = Self { full: self.full, i0, j0, nx: i1 - i0, nz: j1 - j0, values: vec![0; ((i1 - i0) * (j1 - j0)) as usize] };
        for j in j0..j1 {
            for i in i0..i1 {
                let differs = self.cell(i - self.i0, j - self.j0) != other.cell(i - other.i0, j - other.j0);
                out.values[((j - j0) * out.nx + i - i0) as usize] = u8::from(differs);
            }
        }

        out.bounds()
    }

    /// The blocks something can stand in ([`Self::block_rect`]).
    #[must_use]
    pub fn blocks(&self) -> Vec<[i32; 2]> {
        let mut out = std::collections::BTreeSet::new();
        for (k, _) in self.values.iter().enumerate().filter(|&(_, &v)| v != 0) {
            let (i, j) = (k as i32 % self.nx + self.i0, k as i32 / self.nx + self.j0);
            // A cell's strength runs into its neighbours.
            for (a, b) in [(i - 1, j - 1), (i + 1, j - 1), (i - 1, j + 1), (i + 1, j + 1)] {
                out.insert([b.div_euclid(BLOCK), a.div_euclid(BLOCK)]);
            }
        }

        out.into_iter().map(|[j, i]| [i, j]).collect()
    }

    /// A block's square (metres; x0, z0, x1, z1).
    #[must_use]
    pub fn block_rect([i, j]: [i32; 2]) -> [f32; 4] {
        [i * BLOCK, j * BLOCK, (i + 1) * BLOCK, (j + 1) * BLOCK].map(|v| v as f32 * CELL)
    }

    /// The levels that say the strength within a square (metres), for a signature: the same wherever the grid begins.
    pub fn eat(&self, [x0, z0, x1, z1]: [f32; 4], eat: &mut dyn FnMut(&[u8])) {
        eat(&[self.full]);
        let (i0, i1) = ((x0 / CELL).floor() as i32 - 1, (x1 / CELL).ceil() as i32 + 1);
        for j in (z0 / CELL).floor() as i32 - 1..(z1 / CELL).ceil() as i32 + 1 {
            let row = (i0..i1).map(|i| self.cell(i - self.i0, j - self.j0) as u8).collect::<Vec<_>>();
            eat(&row);
        }
    }

    /// Its pieces, the largest first: each with the outline round it (metres), which everything the biome lays in it is inside of. Holes
    /// are left out of the outlines (an area is one polygon), not of the strength.
    #[must_use]
    pub fn pieces(&self) -> Vec<(Vec<(f32, f32)>, Self)> {
        // Grown by the margin, on a grid with room for it.
        let m = MARGIN as i32;
        let (nx, nz) = ((self.nx + 2 * m + 2) as usize, (self.nz + 2 * m + 2) as usize);
        let mut grown = vec![false; nx * nz];
        for (k, _) in self.values.iter().enumerate().filter(|&(_, &v)| v != 0) {
            let (i, j) = (k as i32 % self.nx + m + 1, k as i32 / self.nx + m + 1);
            for b in j - m..=j + m {
                for a in i - m..=i + m {
                    grown[b as usize * nx + a as usize] = true;
                }
            }
        }

        let mut left = grown;
        let mut out = vec![];
        for start in 0..left.len() {
            if !left[start] {
                continue;
            }

            let mut filled = vec![false; nx * nz];
            let mut todo = vec![start];
            left[start] = false;
            while let Some(k) = todo.pop() {
                filled[k] = true;
                // Never at the grid's rim: it has a cell of room.
                for n in [k - 1, k + 1, k - nx, k + nx] {
                    if std::mem::take(&mut left[n]) {
                        todo.push(n);
                    }
                }
            }

            let cells =
                StrokeCells { x0: (self.i0 - m - 1) as f32 * CELL, z0: (self.j0 - m - 1) as f32 * CELL, cell: CELL, nx, nz, filled };
            let mut values = self.values.clone();
            for (k, v) in values.iter_mut().enumerate() {
                let (i, j) = (k as i32 % self.nx + m + 1, k as i32 / self.nx + m + 1);
                if !cells.filled[j as usize * nx + i as usize] {
                    *v = 0;
                }
            }

            let n = cells.filled.iter().filter(|&&f| f).count();
            if let Some(outline) = cells_outline(&cells).into_iter().next() {
                out.push((n, outline, Self { values, ..self.clone() }.trimmed()));
            }
        }

        out.sort_by_key(|p| std::cmp::Reverse(p.0));
        out.into_iter().map(|(_, o, mask)| (o, mask)).collect()
    }

    /// The grid cut to what is painted.
    #[must_use]
    pub fn trimmed(&self) -> Self {
        let mut out = Self::empty(self.full);
        if let Some(b) = self.bounds() {
            out.cover(b);
            for j in 0..out.nz {
                for i in 0..out.nx {
                    out.values[(j * out.nx + i) as usize] = self.cell(i + out.i0 - self.i0, j + out.j0 - self.j0) as u8;
                }
            }
        }

        out
    }

    /// The mask and the outline it was painted with, as an attribute's text.
    #[must_use]
    pub fn encode(&self, outline: &[(f32, f32)]) -> String {
        let mut b = vec![if self.is_density() { 2u8 } else { 1 }];
        for v in [self.i0, self.j0, self.nx, self.nz, outline.len() as i32] {
            b.extend_from_slice(&v.to_le_bytes());
        }

        for &(x, z) in outline {
            b.extend_from_slice(&x.to_le_bytes());
            b.extend_from_slice(&z.to_le_bytes());
        }

        // Runs: a cover's level in the low five bits, the count in the high three (0: seven bits a byte after it, the last without the top
        // bit); a density's level a byte, the count always after it.
        let mut rest = &self.values[..];
        while let Some(&v) = rest.first() {
            let n = rest.iter().take_while(|&&x| x == v).count();
            rest = &rest[n..];
            if n < 8 && !self.is_density() {
                b.push(v | (n as u8) << 5);
                continue;
            }

            b.push(v);
            let mut n = n;
            while n >= 128 {
                b.push((n & 127) as u8 | 128);
                n >>= 7;
            }

            b.push(n as u8);
        }

        to_text(&b)
    }

    /// The mask in an attribute's `text`, for an area whose outline is `now`: moved, turned, scaled or mirrored with it. None when the text
    /// is no mask, or the outline's shape was edited since (the area is its polygon then).
    #[must_use]
    pub fn decode(text: &str, now: &[(f32, f32)]) -> Option<Self> {
        let (mask, was) = Self::read(&from_text(text)?)?;
        if was.len() != now.len() || was.len() < 3 {
            return None;
        }

        let far = |f: &dyn Fn((f32, f32)) -> (f32, f32)| {
            now.iter().zip(&was).map(|(&p, w)| (f(p).0 - w.0).hypot(f(p).1 - w.1)).fold(0.0f32, f32::max)
        };
        if far(&|p| p) < 0.05 {
            return Some(mask);
        }

        // Where the outline's points came from: the affine map three of them far apart give, if it holds for the rest.
        let farthest = |d: &dyn Fn((f32, f32)) -> f32| (0..now.len()).max_by(|&a, &b| d(now[a]).total_cmp(&d(now[b])));
        let o = now[0];
        let b = farthest(&|p| (p.0 - o.0).hypot(p.1 - o.1))?;
        let cross = |p: (f32, f32)| (now[b].0 - o.0) * (p.1 - o.1) - (now[b].1 - o.1) * (p.0 - o.0);
        let c = farthest(&|p| cross(p).abs())?;
        let det = cross(now[c]);
        if det.abs() < 1.0 {
            return None;
        }

        let back = |p: (f32, f32)| {
            let v = cross(p) / det;
            let u = ((p.0 - o.0) * (now[c].1 - o.1) - (p.1 - o.1) * (now[c].0 - o.0)) / det;
            let go = |w0: f32, wb: f32, wc: f32| w0 + u * (wb - w0) + v * (wc - w0);
            (go(was[0].0, was[b].0, was[c].0), go(was[0].1, was[b].1, was[c].1))
        };
        if far(&back) > TOLERANCE {
            return None;
        }

        let mut out = Self::empty(mask.full);
        out.cover(crate::layers::Area(now).bounds(0.0)?);
        out.fill(|x, z| {
            let (a, b) = back((x, z));
            mask.at(a, b)
        });
        Some(out)
    }

    fn read(b: &[u8]) -> Option<(Self, Vec<(f32, f32)>)> {
        let (&version, b) = b.split_first()?;
        let full = match version {
            1 => FULL,
            2 => DENSITY_FULL,
            _ => return None,
        };
        if b.len() < 20 {
            return None;
        }

        let word = |k: usize| b.get(k * 4..k * 4 + 4).map(|w| [w[0], w[1], w[2], w[3]]);
        let int = |k: usize| word(k).map(i32::from_le_bytes);
        let (i0, j0, nx, nz, n) = (int(0)?, int(1)?, int(2)?, int(3)?, int(4)?);
        if !(0..=MOST).contains(&nx) || !(0..=MOST).contains(&nz) || !(0..=1 << 20).contains(&n) {
            return None;
        }

        let mut outline = vec![];
        for k in 0..n as usize {
            outline.push((f32::from_le_bytes(word(5 + 2 * k)?), f32::from_le_bytes(word(6 + 2 * k)?)));
        }

        let size = (nx * nz) as usize;
        let mut values = Vec::with_capacity(size);
        let mut runs = b[20 + 8 * n as usize..].iter();
        while let Some(&r) = runs.next() {
            let (level, mut count) = if full == FULL { (r & FULL, usize::from(r >> 5)) } else { (r, 0) };
            if count == 0 {
                let mut shift = 0;
                loop {
                    let &c = runs.next()?;
                    count |= usize::from(c & 127) << shift;
                    shift += 7;
                    if c & 128 == 0 {
                        break;
                    }

                    if shift > 28 {
                        return None;
                    }
                }
            }

            if values.len() + count > size {
                return None;
            }

            values.resize(values.len() + count, level);
        }

        (values.len() == size).then_some((Self { full, i0, j0, nx, nz, values }, outline))
    }
}

/// The value of a grid at `(u, v)` (cells from the first one's middle), smoothly between the cells.
fn between(u: f32, v: f32, cell: impl Fn(i32, i32) -> f32) -> f32 {
    let (i, j) = (u.floor(), v.floor());
    let (fu, fv) = (u - i, v - j);
    let (i, j) = (i as i32, j as i32);
    let row = |j: i32| cell(i, j) * (1.0 - fu) + cell(i + 1, j) * fu;
    row(j) * (1.0 - fv) + row(j + 1) * fv
}

/// How far in from the border of what is painted the places of a grid are ([`StrengthMask::depths`]).
struct Depths {
    i0: i32,
    j0: i32,
    nx: i32,
    nz: i32,
    values: Vec<f32>,
}

impl Depths {
    fn at(&self, x: f32, z: f32) -> f32 {
        between(x / CELL - 0.5 - self.i0 as f32, z / CELL - 0.5 - self.j0 as f32, |i, j| {
            if i < 0 || j < 0 || i >= self.nx || j >= self.nz { 0.0 } else { self.values[(j * self.nx + i) as usize] }
        })
    }
}

/// A stroke on a mask: one pass of the brush. A place gets the most the brush gave it anywhere along the stroke, once, so that neither
/// holding still nor crossing its own way adds up; the next pass adds to what this one leaves.
#[derive(Clone, Debug)]
pub struct Pass {
    start: StrengthMask,

    /// The most the brush gave each place so far, on the grid of the other two.
    reach: Vec<f32>,
    mask: StrengthMask,
}

impl Pass {
    /// On `start` (a cover is made a density).
    #[must_use]
    pub fn new(start: &StrengthMask) -> Self {
        let start = start.to_density();
        Self { reach: vec![0.0; start.values.len()], mask: start.clone(), start }
    }

    /// The mask as the pass has it so far.
    #[must_use]
    pub fn mask(&self) -> &StrengthMask {
        &self.mask
    }

    /// The brush along `from` .. `to` (metres; the same: one dab).
    pub fn paint(&mut self, from: (f32, f32), to: (f32, f32), brush: &Brush) {
        if !brush.erase {
            self.cover(brush.rect(from, to));
        }

        let Self { start, reach, mask } = self;
        start.brushed(from, to, brush, |k, w| {
            if w <= reach[k] {
                return;
            }

            reach[k] = w;
            let was = f32::from(start.values[k]) / f32::from(DENSITY_FULL);
            mask.values[k] = start.level(match brush.erase {
                false => was + w,
                // At full strength all there is goes, however dense.
                true if brush.strength >= 0.995 => (was - w).min(was * (1.0 - w)),
                true => was - w,
            });
        });
    }

    /// Makes the grids reach over `rect`.
    fn cover(&mut self, rect: [f32; 4]) {
        let (i0, j0, nx, nz) = (self.start.i0, self.start.j0, self.start.nx, self.start.nz);
        self.start.cover(rect);
        self.mask.cover(rect);
        let s = &self.start;
        if (i0, j0, nx, nz) == (s.i0, s.j0, s.nx, s.nz) {
            return;
        }

        let mut reach = vec![0.0; s.values.len()];
        for j in 0..nz {
            for i in 0..nx {
                let (a, b) = (i0 + i - s.i0, j0 + j - s.j0);
                if a < s.nx && b < s.nz {
                    reach[(b * s.nx + a) as usize] = self.reach[(j * nx + i) as usize];
                }
            }
        }

        self.reach = reach;
    }
}

const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Bytes as text: base 64, without padding.
fn to_text(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 4 / 3 + 3);
    for c in bytes.chunks(3) {
        let v = c.iter().fold(0u32, |v, &b| v << 8 | u32::from(b)) << (8 * (3 - c.len()));
        for k in 0..=c.len() {
            out.push(char::from(DIGITS[(v >> (18 - 6 * k) & 63) as usize]));
        }
    }

    out
}

fn from_text(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    for c in text.as_bytes().chunks(4) {
        let mut v = 0u32;
        for &d in c {
            v = v << 6 | DIGITS.iter().position(|&x| x == d)? as u32;
        }

        v <<= 6 * (4 - c.len());
        out.extend_from_slice(&v.to_be_bytes()[1..c.len()]);
    }

    Some(out)
}

/// A painted area as what a biome is laid over. A cover: its fringe a fade, the rest its edge band (`edge` metres wide in the biome). A
/// density: that many times the biome's, its edge band along the border of what is painted.
pub struct Painted<'a> {
    mask: &'a StrengthMask,
    edge: f32,
    within: Option<[f32; 4]>,

    /// A density's.
    depths: Option<Depths>,
}

impl<'a> Painted<'a> {
    /// `within`: only that square of it (metres).
    #[must_use]
    pub fn new(mask: &'a StrengthMask, edge: f32, within: Option<[f32; 4]>) -> Self {
        Self { mask, edge, within, depths: mask.is_density().then(|| mask.depths(within, edge)) }
    }
}

impl Region for Painted<'_> {
    fn bounds(&self, grow: f32) -> Option<[f32; 4]> {
        let [a, b, c, d] = self.mask.bounds()?;
        let [a, b, c, d] = self.within.map_or([a, b, c, d], |w| [a.max(w[0]), b.max(w[1]), c.min(w[2]), d.min(w[3])]);
        (a < c && b < d).then_some([a - grow, b - grow, c + grow, d + grow])
    }

    fn here(&self, x: f32, z: f32) -> Here {
        let s = self.mask.at(x, z);
        let edge = match &self.depths {
            _ if s <= 0.0 => 1.0,
            Some(d) => -d.at(x, z).max(1e-3),
            None => -((s - FRINGE) / (1.0 - FRINGE)).max(1e-3) * self.edge.max(1.0),
        };
        Here { edge, level: f32::NAN, along: f32::NAN, across: f32::NAN }
    }

    fn fade(&self, x: f32, z: f32) -> f32 {
        let s = self.mask.at(x, z);
        if self.depths.is_some() { s } else { (s / FRINGE).clamp(0.0, 1.0) }
    }

    fn passes(&self) -> Option<f32> {
        self.depths.is_some().then_some(MOST_DENSITY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOFT: Brush = Brush { radius: 20.0, softness: 0.6, strength: 1.0, erase: false };

    fn painted() -> StrengthMask {
        pass(&StrengthMask::default(), (100.0, 50.0), (160.0, 70.0), &SOFT)
    }

    fn pass(m: &StrengthMask, from: (f32, f32), to: (f32, f32), brush: &Brush) -> StrengthMask {
        let mut p = Pass::new(m);
        p.paint(from, to, brush);
        p.mask().clone()
    }

    #[test]
    fn a_stroke_is_full_in_the_middle_and_soft_at_its_rim_and_erasing_cuts_it() {
        let m = painted();
        assert!(m.at(130.0, 60.0) > 0.99);
        let rim = m.at(100.0, 50.0 - 15.0);
        assert!(rim > 0.02 && rim < 0.8, "{rim}");
        assert_eq!(m.at(100.0, 20.0), 0.0);
        let m = pass(&m, (130.0, 60.0), (130.0, 60.0), &Brush { softness: 0.0, erase: true, ..SOFT });
        assert_eq!(m.at(130.0, 60.0), 0.0);
        assert_eq!(m.pieces().len(), 2, "cut in two");
    }

    #[test]
    fn everything_painted_is_inside_its_outline() {
        let m = pass(&painted(), (400.0, -90.0), (400.0, -90.0), &SOFT);
        let pieces = m.pieces();
        assert_eq!(pieces.len(), 2);
        let mut seen = 0;
        for x in (60..460).step_by(1) {
            for z in -130..110 {
                let (x, z) = (x as f32 + 0.37, z as f32 + 0.61);
                if m.at(x, z) > 0.0 {
                    seen += 1;
                    let held = pieces.iter().filter(|(o, p)| p.at(x, z) == m.at(x, z) && inside(o, x, z)).count();
                    assert_eq!(held, 1, "{x} {z}");
                }
            }
        }

        assert!(seen > 3000);
    }

    #[test]
    fn it_reads_back_and_follows_its_outline_but_not_an_edited_one() {
        let m = painted().trimmed();
        let outline = m.pieces().remove(0).0;
        let text = m.encode(&outline);
        assert!(text.len() < 3000, "{}", text.len());
        assert_eq!(StrengthMask::decode(&text, &outline), Some(m.clone()));

        // Turned by 90 degrees, mirrored and moved.
        let go = |(x, z): (f32, f32)| (z + 300.0, x - 40.0);
        let there = outline.iter().map(|&p| go(p)).collect::<Vec<_>>();
        let moved = StrengthMask::decode(&text, &there).expect("it follows");
        for p in [(130.0, 60.0), (100.0, 34.0), (90.0, 45.0)] {
            let (a, b) = (m.at(p.0, p.1), moved.at(go(p).0, go(p).1));
            assert!((a - b).abs() < 0.12, "{p:?} {a} {b}");
        }

        let mut edited = outline.clone();
        edited[1].0 += 5.0;
        assert_eq!(StrengthMask::decode(&text, &edited), None);
        assert_eq!(StrengthMask::decode("nonsense!", &outline), None);
        assert_eq!(StrengthMask::decode(&text[..text.len() / 2], &outline), None);
    }

    #[test]
    fn passes_add_up_and_a_stroke_is_one() {
        let half = Brush { strength: 0.5, ..SOFT };
        let (a, b) = ((100.0, 50.0), (160.0, 70.0));
        let mid = |m: &StrengthMask| m.at(130.0, 60.0);
        let mut p = Pass::new(&StrengthMask::default());
        for (from, to) in [(a, a), (a, b), (b, a), (a, b), (b, (300.0, 200.0))] {
            p.paint(from, to, &half);
        }

        assert!((mid(p.mask()) - 0.5).abs() < 0.02, "over itself, it is still one pass: {}", mid(p.mask()));
        let mut m = p.mask().clone();
        for want in [1.0, 1.5, 2.0, 2.5, 3.0, 3.0] {
            m = pass(&m, a, b, &half);
            assert!((mid(&m) - want).abs() < 0.03, "{} {want}", mid(&m));
        }

        m = pass(&m, a, b, &Brush { erase: true, ..half });
        assert!((mid(&m) - 2.5).abs() < 0.03);
        m = pass(&m, a, b, &Brush { erase: true, ..SOFT });
        assert_eq!(mid(&m), 0.0, "at full strength all of it goes");
    }

    #[test]
    fn a_cover_reads_as_it_was_and_painting_on_it_keeps_its_middle() {
        let poly = [(0.0, 0.0), (150.0, 10.0), (140.0, 120.0), (10.0, 100.0)];
        let m = StrengthMask::from_polygon(&poly, 10.0, 6.0).trimmed();
        let text = m.encode(&poly);
        assert_eq!(from_text(&text).unwrap()[0], 1, "the version they were written with");
        assert_eq!(StrengthMask::decode(&text, &poly), Some(m.clone()));

        let d = m.to_density();
        assert!(d.is_density() && (d.at(70.0, 60.0) - 1.0).abs() < 1e-3 && (d.at(70.0, 7.0) - 1.0).abs() < 1e-3);
        // A polygon's textures go by much the same cover.
        let m = StrengthMask::from_polygon(&poly, 10.0, 0.0);
        let c = m.to_density().to_cover(10.0);
        assert!(!c.is_density());
        for p in [(70.0, 60.0), (8.0, 50.0), (12.0, 50.0), (75.0, 8.0), (200.0, 50.0)] {
            assert!((c.at(p.0, p.1) - m.at(p.0, p.1)).abs() < 0.2, "{p:?} {} {}", c.at(p.0, p.1), m.at(p.0, p.1));
        }
    }

    #[test]
    fn depths_are_the_distances_to_the_border_whole_or_in_part() {
        let m = pass(&painted(), (110.0, 90.0), (110.0, 90.0), &Brush { softness: 0.0, radius: 9.0, ..SOFT });
        let (whole, part) = (m.depths(None, 12.0), m.depths(Some([96.0, 40.0, 144.0, 88.0]), 12.0));
        let empty = (20..110).flat_map(|i| (0..70).map(move |j| (i, j))).filter(|&(i, j)| m.cell(i - m.i0, j - m.j0) == 0.0);
        let empty = empty.map(|(i, j)| StrengthMask::centre(i, j)).collect::<Vec<_>>();
        for i in 48..72 {
            for j in 20..44 {
                let (x, z) = StrengthMask::centre(i, j);
                let want = empty.iter().map(|e| (e.0 - x).hypot(e.1 - z)).fold(f32::MAX, f32::min).min(14.0);
                assert!((whole.at(x, z) - want).abs() < 1e-3, "{x} {z}: {} {want}", whole.at(x, z));
                assert!((part.at(x, z) - want).abs() < 1e-3);
            }
        }
    }

    #[test]
    fn another_pass_fills_the_gaps_and_leaves_the_trees_there() {
        use crate::biomes::{builtin, generate_painted};

        let brush = Brush { radius: 60.0, softness: 0.5, strength: 0.5, erase: false };
        for name in ["Broadleaf wood", "Pine forest"] {
            let biome = builtin().into_iter().find(|b| b.name == name).unwrap();
            let sets = biome.resolve(&[]);
            let mut m = StrengthMask::default();
            let mut was = crate::biomes::Items::default();
            for k in 0..6 {
                m = pass(&m, (60.0, 60.0), (260.0, 90.0), &brush);
                let now = generate_painted(&biome, &sets, &m, None, &|_, _| 0.0, &|_, _| false, 3);
                let gone = |a: &[crate::placing::Placed], b: &[crate::placing::Placed]| {
                    let b = b.iter().map(|p| (p.x.to_bits(), p.z.to_bits())).collect::<std::collections::HashSet<_>>();
                    a.iter().filter(|p| !b.contains(&(p.x.to_bits(), p.z.to_bits()))).count()
                };
                assert!(now.trees.len() > was.trees.len() && now.undergrowth.len() > was.undergrowth.len(), "{name} {k}");
                let (trees, plants) = (gone(&was.trees, &now.trees), gone(&was.undergrowth, &now.undergrowth));
                assert!(trees * 100 <= was.trees.len(), "{name} {k}: {trees} trees of {} went", was.trees.len());
                assert!(plants * 40 <= was.undergrowth.len(), "{name} {k}: {plants} plants of {} went", was.undergrowth.len());
                if k >= 2 {
                    assert_eq!(gone(&was.rocks, &now.rocks), 0);
                }

                was = now;
            }
        }
    }

    #[test]
    fn a_biome_laid_by_blocks_is_the_biome_laid_whole() {
        use crate::biomes::{builtin, generate, generate_painted};

        let biome = builtin().into_iter().find(|b| b.name == "Pine forest").unwrap();
        let mut sets = biome.resolve(&[]);
        let base = vec![(-3.0, -2.0), (3.0, -2.0), (3.0, 2.0), (-3.0, 2.0)];
        sets.bases = sets.rocks.entries.iter().map(|e| (e.key.clone(), base.clone())).collect();
        assert!(biome.rock_plants > 0.0, "plants round the rocks too");
        let place = |p: &crate::placing::Placed| (p.x.to_bits(), p.z.to_bits(), p.scale.to_bits(), p.key.clone());
        // A cover, one pass, and as dense as passes make it.
        let brush = Brush { radius: 50.0, ..SOFT };
        let one = pass(&StrengthMask::default(), (60.0, 60.0), (200.0, 130.0), &brush);
        let three = pass(&pass(&one, (60.0, 60.0), (200.0, 130.0), &brush), (60.0, 60.0), (200.0, 130.0), &brush);
        let drawn = [(20.0, 10.0), (240.0, 60.0), (220.0, 180.0), (30.0, 110.0)];
        for m in [StrengthMask::from_polygon(&drawn, biome.edge, 9.0), one, three] {
            let lay = |b| generate_painted(&biome, &sets, &m, b, &|_, _| 0.0, &|_, _| false, 3);
            let all = |i: &crate::biomes::Items| {
                [&i.trees, &i.undergrowth, &i.rocks].into_iter().flatten().map(place).collect::<std::collections::BTreeSet<_>>()
            };
            let whole = all(&lay(None));
            let mut blocks = std::collections::BTreeSet::new();
            for b in m.blocks() {
                for p in all(&lay(Some(b))) {
                    assert!(blocks.insert(p), "in one block only");
                }
            }

            let differ = whole.symmetric_difference(&blocks).count();
            assert!(whole.len() > 300 && differ * 100 < whole.len(), "{differ} of {} differ", whole.len());
            let outline = m.pieces().remove(0).0;
            assert!(lay(None).undergrowth.iter().chain(&lay(None).trees).all(|p| inside(&outline, p.x, p.z)));
        }

        // A polygon made a mask keeps what stands past its edge band.
        let poly = [(0.0, 0.0), (150.0, 10.0), (140.0, 120.0), (10.0, 100.0)];
        let deep = |i: &crate::biomes::Items| {
            let list = i.trees.iter().filter(|p| inside(&poly, p.x, p.z) && boundary_distance(&poly, p.x, p.z) > biome.edge + 4.0);
            list.map(place).collect::<std::collections::BTreeSet<_>>()
        };
        let was = deep(&generate(&biome, &sets, &poly, &|_, _| 0.0, &|_, _| false, 3));
        let m = StrengthMask::from_polygon(&poly, biome.edge, 0.0);
        let now = deep(&generate_painted(&biome, &sets, &m, None, &|_, _| 0.0, &|_, _| false, 3));
        assert!(was.len() > 50 && was.symmetric_difference(&now).count() * 20 < was.len(), "{} {}", was.len(), now.len());
    }
}
