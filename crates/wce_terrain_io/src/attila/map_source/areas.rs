//! What the map data builder makes of the hexes of each region: its areas (touching hexes of one kind), which touch and can be walked
//! between, and which regions touch.
//!
//! Ported from CAIME's `MapDataAreas` and `MapDataRegionLinks` (see THIRD_PARTY.md).

use std::collections::{HashMap, HashSet, VecDeque};

use super::grid::{Geometry, Grid, HexRect};
use super::map_hex::{Cell, Terrain};

/// A hex's kind to the builder; the values are the file's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum AreaKind {
    Land = 0,
    Beach = 1,
    Bridge = 3,
    Sea = 4,
    Cliff = 6,
    Impassable = 7,

    /// A cliff a bridge ends at.
    BridgeCliff = 8,
}

/// Which areas share a walking group.
#[derive(PartialEq, Eq)]
enum Walked {
    Land,
    Sea,

    /// Nothing: the area is a group of its own.
    No,
}

impl AreaKind {
    /// From the file's number.
    #[must_use]
    pub fn from_u8(v: u8) -> Option<Self> {
        [Self::Land, Self::Beach, Self::Bridge, Self::Sea, Self::Cliff, Self::Impassable, Self::BridgeCliff]
            .into_iter()
            .find(|k| *k as u8 == v)
    }

    #[must_use]
    pub fn is_sea(self) -> bool {
        matches!(self, Self::Sea | Self::Bridge)
    }

    fn is_land(self) -> bool {
        matches!(self, Self::Land | Self::Beach)
    }

    /// Whether a unit steps from one to the other.
    #[must_use]
    pub fn crosses_to(self, to: Self) -> bool {
        self.is_land() && to.is_land()
            || self.is_sea() && to.is_sea()
            || self == Self::Beach && to.is_sea()
            || self.is_sea() && to == Self::Beach
    }

    fn walked(self) -> Walked {
        match self {
            Self::Land | Self::Beach | Self::BridgeCliff => Walked::Land,
            Self::Sea | Self::Bridge => Walked::Sea,
            Self::Cliff | Self::Impassable => Walked::No,
        }
    }
}

/// The kind of every hex. A cliff counts as a bridge's unless the bridge is the hex to its east: the builder's own check starts one
/// neighbour late.
#[must_use]
pub fn kinds(cells: &[Cell], grid: Grid) -> Vec<AreaKind> {
    let bridge = |h: usize| cells[h].is_passable() && cells[h].is_sea() && cells[h].is_bridge();
    cells
        .iter()
        .enumerate()
        .map(|(h, c)| match c.terrain() {
            _ if !c.is_passable() => AreaKind::Impassable,
            Terrain::Sea if c.is_bridge() => AreaKind::Bridge,
            Terrain::Sea => AreaKind::Sea,
            Terrain::Beach => AreaKind::Beach,
            Terrain::Cliff if grid.neighbours(h)[1..].iter().flatten().any(|&n| bridge(n)) => AreaKind::BridgeCliff,
            Terrain::Cliff => AreaKind::Cliff,
            Terrain::Land => AreaKind::Land,
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct Area {
    pub region: usize,

    /// Its place among its region's areas.
    pub index: usize,
    pub kind: AreaKind,
    pub rect: HexRect,
    pub hexes: u32,

    /// Areas of one group can be walked between.
    pub group: usize,

    /// The hex nearest its rectangle's middle.
    pub centre: usize,

    /// The areas it touches, by whether a unit can cross to them.
    pub crossed: Vec<usize>,
    pub blocked: Vec<usize>,
}

/// A map's areas.
#[derive(Debug, Default)]
pub struct Areas {
    pub kinds: Vec<AreaKind>,

    /// Every hex's area.
    pub of_hex: Vec<usize>,
    pub areas: Vec<Area>,

    /// Every region's areas.
    pub of_region: Vec<Vec<usize>>,
}

impl Areas {
    /// From the hexes and the region of each; `earlier` the centres to take when others are exactly as near.
    #[must_use]
    pub fn new(cells: &[Cell], regions: &[usize], region_count: usize, grid: Grid, geometry: &Geometry, earlier: &HashSet<usize>) -> Self {
        let mut a = Self { kinds: kinds(cells, grid), of_region: vec![Vec::new(); region_count], ..Self::default() };
        a.find(regions, grid);
        a.group(grid);
        a.touch(grid);
        a.centres(grid, geometry, earlier);
        a
    }

    fn find(&mut self, regions: &[usize], grid: Grid) {
        const NONE: usize = usize::MAX;
        self.of_hex = vec![NONE; grid.count()];
        let mut queue = VecDeque::new();
        for start in 0..grid.count() {
            if self.of_hex[start] != NONE {
                continue;
            }

            let (id, region, kind) = (self.areas.len(), regions[start], self.kinds[start]);
            let mut area = Area {
                region,
                index: self.of_region[region].len(),
                kind,
                rect: HexRect::NONE,
                hexes: 0,
                group: 0,
                centre: start,
                crossed: Vec::new(),
                blocked: Vec::new(),
            };
            self.of_region[region].push(id);
            self.of_hex[start] = id;
            queue.push_back(start);
            while let Some(h) = queue.pop_front() {
                area.rect.add((grid.column(h), grid.row(h)));
                area.hexes += 1;
                for n in grid.neighbours(h).into_iter().flatten() {
                    if self.of_hex[n] == NONE && regions[n] == region && self.kinds[n] == kind {
                        self.of_hex[n] = id;
                        queue.push_back(n);
                    }
                }
            }
            self.areas.push(area);
        }
    }

    /// The walking groups, numbered region by region: land areas that touch, or touch one bridge, which itself stays with the sea.
    fn group(&mut self, grid: Grid) {
        fn root(parent: &mut [usize], mut x: usize) -> usize {
            while parent[x] != x {
                parent[x] = parent[parent[x]];
                x = parent[x];
            }
            x
        }

        // The second half stands for the bridges as the land sees them.
        let count = self.areas.len();
        let mut parent: Vec<usize> = (0..count * 2).collect();
        for h in 0..grid.count() {
            let a = self.of_hex[h];
            for n in grid.neighbours(h).into_iter().flatten() {
                let b = self.of_hex[n];
                let (ka, kb) = (self.areas[a].kind, self.areas[b].kind);
                let other = if a == b || ka.walked() == Walked::No {
                    continue;
                } else if ka.walked() == kb.walked() {
                    b
                } else if ka.walked() == Walked::Land && kb == AreaKind::Bridge {
                    count + b
                } else {
                    continue;
                };
                let (ra, rb) = (root(&mut parent, a), root(&mut parent, other));
                parent[rb] = ra;
            }
        }

        let mut groups = HashMap::new();
        let mut next = 0;
        for &a in self.of_region.iter().flatten() {
            let mut new = || {
                next += 1;
                next - 1
            };
            self.areas[a].group =
                if self.areas[a].kind.walked() == Walked::No { new() } else { *groups.entry(root(&mut parent, a)).or_insert_with(new) };
        }
    }

    /// The areas each touches, in the order the builder meets them: column by column.
    fn touch(&mut self, grid: Grid) {
        for h in grid.by_column() {
            let a = self.of_hex[h];
            for n in grid.neighbours(h).into_iter().flatten() {
                let b = self.of_hex[n];
                if a == b {
                    continue;
                }

                let crosses = self.kinds[h].crosses_to(self.kinds[n]);
                let list = if crosses { &mut self.areas[a].crossed } else { &mut self.areas[a].blocked };
                if !list.contains(&b) {
                    list.push(b);
                }
            }
        }
    }

    /// The first of the nearest hexes, column by column, in single precision (its rounding decides between equals); an earlier centre
    /// when it is as near, the rounding aside.
    fn centres(&mut self, grid: Grid, geometry: &Geometry, earlier: &HashSet<usize>) {
        const ROUNDING: f32 = 1.001;
        let middles: Vec<(f32, f32)> = self
            .areas
            .iter()
            .map(|a| {
                let [(x0, y0), (x1, y1)] = geometry.bounds(&a.rect);
                ((x0 + x1) / 2.0, (y0 + y1) / 2.0)
            })
            .collect();
        let distance = |h: usize, a: usize| {
            let (x, y) = geometry.centre((grid.column(h), grid.row(h)));
            let (dx, dy) = (x - middles[a].0, y - middles[a].1);
            dx * dx + dy * dy
        };
        let mut nearest = vec![f32::MAX; self.areas.len()];
        for h in grid.by_column() {
            let a = self.of_hex[h];
            let d = distance(h, a);
            if d < nearest[a] {
                nearest[a] = d;
                self.areas[a].centre = h;
            }
        }
        for &h in earlier.iter().filter(|&&h| h < self.of_hex.len()) {
            let a = self.of_hex[h];
            if distance(h, a) <= nearest[a] * ROUNDING {
                self.areas[a].centre = h;
            }
        }
    }

    /// Every region's sea flag: whether its first area that isn't impassable is sea.
    #[must_use]
    pub fn sea_flags(&self) -> Vec<bool> {
        let first = |r: &Vec<usize>| r.iter().map(|&a| self.areas[a].kind).find(|&k| k != AreaKind::Impassable);
        self.of_region.iter().map(|r| first(r).is_some_and(AreaKind::is_sea)).collect()
    }
}

/// A region another touches, and over how many of the other's hexes.
pub type Link = (usize, u32);

/// The regions a region touches: with a hex a unit can cross at (how many) or without (how many touch), those with its own sea flag
/// apart from the others.
#[derive(Clone, Debug, Default)]
pub struct Links {
    pub crossed_same: Vec<Link>,
    pub blocked_same: Vec<Link>,
    pub crossed_other: Vec<Link>,
    pub blocked_other: Vec<Link>,
}

/// Every region's.
#[must_use]
pub fn links(regions: &[usize], grid: Grid, kinds: &[AreaKind], sea: &[bool]) -> Vec<Links> {
    fn count(list: &mut Vec<Link>, others: &[usize]) {
        for &o in others {
            match list.iter_mut().find(|l| l.0 == o) {
                Some(l) => l.1 += 1,
                None => list.push((o, 1)),
            }
        }
    }

    let mut touched: Vec<Vec<Link>> = vec![Vec::new(); sea.len()];
    let mut crossed = touched.clone();
    let (mut touches, mut crosses) = (Vec::new(), Vec::new());
    for h in grid.by_column() {
        touches.clear();
        crosses.clear();
        for n in grid.neighbours(h).into_iter().flatten().filter(|&n| regions[n] != regions[h]) {
            if !touches.contains(&regions[n]) {
                touches.push(regions[n]);
            }
            if kinds[h].crosses_to(kinds[n]) && !crosses.contains(&regions[n]) {
                crosses.push(regions[n]);
            }
        }
        count(&mut touched[regions[h]], &touches);
        count(&mut crossed[regions[h]], &crosses);
    }

    (0..sea.len())
        .map(|r| {
            let blocked = touched[r].iter().copied().filter(|l| !crossed[r].iter().any(|c| c.0 == l.0));
            let same = |l: &Link| sea[l.0] == sea[r];
            let (blocked_same, blocked_other) = blocked.partition(same);
            let (crossed_same, crossed_other) = crossed[r].iter().copied().partition(same);
            Links { crossed_same, blocked_same, crossed_other, blocked_other }
        })
        .collect()
}
