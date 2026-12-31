//! Whether the game can give a town its zone, the hexes nobody else walks on (docs/re/settlement_zones.md). A new campaign starts with
//! the main slot's and the port's together: when it can't, neither is put to use, and their cards in the province panel stay blank. Then it
//! adds the other slots one by one, with all of the town's sprawl where one can't be added by itself.
//!
//! A zone can be had when
//! - no land hex beside it is a narrow way: the free land around that hex has to be in one stretch;
//! - it cuts none of its region's land off from the rest;
//! - it is in one piece.
//!
//! Where one of the first two fails, the game adds to the zone what the town's sprawl has there, and looks again.

use std::collections::{BTreeSet, HashSet};

use super::edits::grid;
use super::grid::{Grid, HexRect};
use super::ground::{Kind, kind};
use super::map_hex::MapHex;
use super::settlements::{Hexes, Settlement};

/// What keeps a zone from being given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Free land on two sides or more of a hex beside the zone (`outside`), which would be the only way between them.
    Narrow { zone: usize, outside: usize },

    /// Two stretches of the hexes beside the zone, with no way from one to the other any more.
    Cut(Vec<usize>, Vec<usize>),

    /// Not in one piece.
    Pieces,
}

impl Fault {
    /// The reason, as a move is refused with.
    #[must_use]
    pub fn reason(&self) -> &'static str {
        match self {
            Self::Narrow { .. } => "the land beside its hexes narrows to one hex, which the game doesn't allow",
            Self::Cut(..) => "its hexes cut the region's land in two, which the game doesn't allow",
            Self::Pieces => "its hexes are not in one piece",
        }
    }
}

struct Zones<'a> {
    m: &'a MapHex,
    grid: Grid,
    region: Option<u32>,
    sprawl: HashSet<usize>,
}

/// What keeps the game from giving a region's town the hexes of its slots, if anything: with the main slot and the port, then with each of
/// the others added in any order they touch in (the game's is random), when it can't have all the sprawl.
#[must_use]
pub fn fault(m: &MapHex, region: u32, town: &Settlement) -> Option<Fault> {
    let z = Zones { m, grid: grid(m), region: Some(region), sprawl: town.footprint.iter().copied().collect() };
    let start: BTreeSet<usize> = town.slots[0].hexes.iter().chain(&town.port.hexes).copied().collect();
    let zone = match z.grown(start) {
        Ok(zone) => zone,
        Err(fault) => return Some(fault),
    };
    if town.slots.len() == 1 || z.grown(zone.iter().chain(&town.footprint).copied().collect()).is_ok() {
        return None;
    }

    let mut seen = HashSet::from([0u32]);
    let mut open = vec![(0u32, zone)];
    while let Some((has, zone)) = open.pop() {
        for (i, slot) in town.slots.iter().enumerate().skip(1) {
            let now = has | 1 << i;
            let touches = |h: &usize| zone.contains(h) || z.around(*h).any(|n| zone.contains(&n));
            if now == has || slot.hexes.is_empty() || !slot.hexes.iter().any(touches) || !seen.insert(now) {
                continue;
            }
            match z.grown(zone.iter().chain(&slot.hexes).copied().collect()) {
                Ok(zone) => open.push((now, zone)),
                Err(fault) => return Some(fault),
            }
        }
    }
    None
}

/// The regions whose towns the game can't give their hexes, with why.
#[must_use]
pub fn faults(m: &MapHex) -> Vec<(&str, Fault)> {
    let grid = grid(m);
    let regions: Vec<usize> = m.cells.iter().map(|c| c.region().map_or(usize::MAX, |r| r as usize)).collect();
    let mut rects = vec![HexRect::NONE; m.land_regions.len()];
    for (h, r) in regions.iter().enumerate() {
        if let Some(rect) = rects.get_mut(*r) {
            rect.add((grid.column(h), grid.row(h)));
        }
    }
    let hexes = Hexes { cells: &m.cells, regions: &regions, grid };
    let of = |(i, rect): (usize, &HexRect)| {
        let town = hexes.settlement(i, rect).filter(|_| rect.min.0 <= rect.max.0)?;
        Some((m.land_regions[i].as_str(), fault(m, i as u32, &town)?))
    };
    rects.iter().enumerate().filter_map(of).collect()
}

impl Zones<'_> {
    fn around(&self, h: usize) -> impl Iterator<Item = usize> + use<> {
        self.grid.around(h).into_iter().flatten()
    }

    fn kind(&self, h: usize) -> Kind {
        kind(&self.m.cells, self.grid, h)
    }

    /// The zone with what the game adds to have it.
    fn grown(&self, mut zone: BTreeSet<usize>) -> Result<BTreeSet<usize>, Fault> {
        while let Some(fault) = self.shuts(&zone) {
            let of_sprawl = |h: &usize| self.sprawl.contains(h) && !zone.contains(h);
            let more: Vec<usize> = match &fault {
                Fault::Narrow { zone, .. } => self.around(*zone).filter(of_sprawl).collect(),
                Fault::Cut(a, b) => a.iter().chain(b).copied().filter(of_sprawl).collect(),
                Fault::Pieces => vec![],
            };
            if more.is_empty() {
                return Err(fault);
            }
            zone.extend(more);
        }

        let Some(&first) = zone.first() else { return Ok(zone) };
        let (mut seen, mut open) = (HashSet::from([first]), vec![first]);
        while let Some(h) = open.pop() {
            open.extend(self.around(h).filter(|n| zone.contains(n)).filter(|&n| seen.insert(n)));
        }
        if seen.len() < zone.len() { Err(Fault::Pieces) } else { Ok(zone) }
    }

    /// A narrow way or a cut the zone would make.
    fn shuts(&self, zone: &BTreeSet<usize>) -> Option<Fault> {
        let free = |h: usize| self.kind(h) == Kind::Land && !zone.contains(&h);
        let mut beside: Vec<usize> = vec![];
        for &h in zone {
            for n in self.around(h).filter(|&n| free(n)) {
                if beside.contains(&n) {
                    continue;
                }
                beside.push(n);
                let open = self.grid.around(n).map(|o| o.is_some_and(free));
                let stretches = (0..6).filter(|&i| open[i] && !open[(i + 1) % 6]).count();
                if stretches > 1 {
                    return Some(Fault::Narrow { zone: h, outside: n });
                }
            }
        }

        let mut left: HashSet<usize> = beside.iter().copied().collect();
        let mut groups: Vec<Vec<usize>> = vec![];
        for &h in &beside {
            if left.remove(&h) {
                let mut group = vec![h];
                let mut i = 0;
                while let Some(&at) = group.get(i) {
                    group.extend(self.around(at).filter(|n| left.remove(n)));
                    i += 1;
                }
                groups.push(group);
            }
        }
        let nothing = BTreeSet::new();
        for (i, a) in groups.iter().enumerate() {
            let (now, was) = (self.reached(a[0], zone), self.reached(a[0], &nothing));
            if let Some(b) = groups[i + 1..].iter().find(|b| was.contains(&b[0]) && !now.contains(&b[0])) {
                return Some(Fault::Cut(a.clone(), b.clone()));
            }
        }
        None
    }

    /// Where the game's search gets to from a hex over the region's land and the rivers, round a zone.
    fn reached(&self, from: usize, zone: &BTreeSet<usize>) -> HashSet<usize> {
        let (mut seen, mut open) = (HashSet::from([from]), vec![from]);
        while let Some(h) = open.pop() {
            let own = self.m.cells[h].region() == self.region;
            let goes = |n: &usize| match (self.kind(h), self.kind(*n)) {
                (Kind::Land, Kind::Land) => own,
                (Kind::Land, Kind::River) | (Kind::River, Kind::Land) => true,
                _ => false,
            };
            let next: Vec<usize> = self.around(h).filter(|n| !zone.contains(n)).filter(goes).collect();
            open.extend(next.into_iter().filter(|&n| seen.insert(n)));
        }
        seen
    }
}
