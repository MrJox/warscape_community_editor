//! The settlements as the map data builder finds them in the hexes: the footprint, the building slots and where a building stands in
//! each, the port and its dock.
//!
//! Ported from CAIME's `MapDataSprawlFill`, `MapDataSlotSettlement` and `MapDataSlotPositions` (see THIRD_PARTY.md).

use std::collections::{BTreeMap, HashSet};

use super::grid::{Grid, HexRect};
use super::map_hex::{Cell, MAIN_SLOT, PORT_SLOT};

/// Up to this many slots, the port counted, the builder takes the positions as it finds them.
const UNCHECKED_SLOTS: usize = 4;

/// How many sea hexes a port's position has, itself and its neighbours.
const PORT_SEA_HEXES: usize = 2;

/// A slot's hexes, and those its building can stand on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Slot {
    pub hexes: Vec<usize>,
    pub positions: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settlement {
    /// The main slot, then slots 2 upwards.
    pub slots: Vec<Slot>,

    /// Empty without one.
    pub port: Slot,

    /// All its hexes, column by column, and their rectangle.
    pub footprint: Vec<usize>,
    pub rect: HexRect,

    /// The sea hex its ships dock at.
    pub dock: Option<usize>,
}

impl Settlement {
    /// Where the campaign's UI has it: its main slot's first position, or its first hex without one.
    #[must_use]
    pub fn ui_hex(&self) -> usize {
        let main = &self.slots[0];
        main.positions.first().copied().unwrap_or_else(|| main.hexes[0])
    }
}

/// A map's hexes, as the settlements are found in them.
#[derive(Clone, Copy)]
pub struct Hexes<'a> {
    pub cells: &'a [Cell],

    /// The region of each.
    pub regions: &'a [usize],
    pub grid: Grid,
}

impl Hexes<'_> {
    /// A region's settlement: from its first plain land hex of a town slot, column by column, over the sprawl. `rect` is the region's.
    #[must_use]
    pub fn settlement(&self, region: usize, rect: &HexRect) -> Option<Settlement> {
        let seed = (rect.min.0..=rect.max.0)
            .flat_map(|c| (rect.min.1..=rect.max.1).map(move |r| self.grid.at(c, r)))
            .find(|&h| self.regions[h] == region && self.cells[h].slot().is_some() && self.cells[h].is_plain_land())?;
        let footprint = self.sprawl(seed, region);
        let slot =
            |s: u8| Slot { hexes: footprint.iter().copied().filter(|&h| self.cells[h].slot() == Some(s)).collect(), positions: Vec::new() };
        let main = slot(MAIN_SLOT);
        if main.hexes.is_empty() {
            return None;
        }

        let last = footprint.iter().filter_map(|&h| self.cells[h].slot()).max()?;
        let mut rect = HexRect::NONE;
        footprint.iter().for_each(|&h| rect.add((self.grid.column(h), self.grid.row(h))));
        let mut s = Settlement {
            slots: std::iter::once(main).chain((PORT_SLOT + 1..=last).map(slot)).collect(),
            port: slot(PORT_SLOT),
            rect,
            dock: footprint.iter().copied().find(|&h| self.cells[h].is_open_sea()),
            footprint,
        };
        self.place(&mut s);
        Some(s)
    }

    /// The sprawl around a hex, column by column: the region's own, and any region's water, from which it only goes on over water.
    fn sprawl(&self, seed: usize, region: usize) -> Vec<usize> {
        let water = |h: usize| self.cells[h].is_sea() || !self.cells[h].is_passable();
        let mut seen = HashSet::from([seed]);
        let mut pending = vec![seed];
        let mut filled = Vec::new();
        while let Some(h) = pending.pop() {
            if !self.cells[h].is_sprawl() || self.regions[h] != region && !water(h) {
                continue;
            }

            filled.push(h);
            for n in self.grid.neighbours(h).into_iter().flatten() {
                if self.cells[n].is_sprawl() && (!water(h) || water(n)) && seen.insert(n) {
                    pending.push(n);
                }
            }
        }
        filled.sort_by_key(|&h| (self.grid.column(h), self.grid.row(h)));
        filled
    }

    fn sea_around(&self, h: usize) -> usize {
        self.with_neighbours(h).filter(|&h| self.cells[h].is_open_sea()).count()
    }

    fn with_neighbours(&self, h: usize) -> impl Iterator<Item = usize> {
        std::iter::once(h).chain(self.grid.around(h).into_iter().flatten())
    }

    /// Where the buildings stand: the hexes whose neighbours are all of their slot; then, with enough slots, only those kept by
    /// [`Self::kept`] against the slots around.
    fn place(&self, s: &mut Settlement) {
        for slot in s.slots.iter_mut().chain([&mut s.port]) {
            let inside =
                |h: &usize| self.grid.around(*h).into_iter().all(|n| n.is_some_and(|n| self.cells[n].slot() == self.cells[*h].slot()));
            slot.positions = slot.hexes.iter().copied().filter(inside).collect();
        }

        let has_port = !s.port.hexes.is_empty();
        if has_port {
            let by_sea: Vec<usize> = s.port.positions.iter().copied().filter(|&h| self.sea_around(h) == PORT_SEA_HEXES).collect();
            s.port.positions = if by_sea.is_empty() { s.port.positions.iter().copied().take(1).collect() } else { by_sea };
        }
        if s.slots.len() + usize::from(has_port) > UNCHECKED_SLOTS {
            // `None`: the builder gives the settlement up there, and what is placed so far stays.
            let _ = self.check(s);
        }
    }

    fn check(&self, s: &mut Settlement) -> Option<()> {
        let hexes: BTreeMap<u8, Vec<usize>> = [(MAIN_SLOT, s.slots[0].hexes.clone()), (PORT_SLOT, s.port.hexes.clone())]
            .into_iter()
            .chain(s.slots.iter().enumerate().skip(1).map(|(i, slot)| (i as u8 + PORT_SLOT, slot.hexes.clone())))
            .filter(|(k, h)| *k != PORT_SLOT || !h.is_empty())
            .collect();
        let touching: BTreeMap<u8, Vec<u8>> = hexes.iter().map(|(&k, h)| (k, self.touching(k, h))).collect();
        let of = |slots: &[u8]| -> HashSet<usize> { slots.iter().filter_map(|k| hexes.get(k)).flatten().copied().collect() };

        let main = of(&[MAIN_SLOT, PORT_SLOT]);
        if !s.port.hexes.is_empty() {
            s.port.positions = self.kept(&s.port, &main, true)?;
        }
        s.slots[0].positions = self.kept(&s.slots[0], &main, false)?;
        for (i, slot) in s.slots.iter_mut().enumerate().skip(1) {
            let me = i as u8 + PORT_SLOT;
            let mine = &touching[&me];
            for &other in mine {
                let visited: Vec<u8> = mine.iter().copied().filter(|&o| o != other).collect();
                if !reaches_main(other, &visited, &touching) {
                    continue;
                }

                let mut group = vec![me, other];
                if other == MAIN_SLOT {
                    group.push(PORT_SLOT);
                } else {
                    let theirs = touching.get(&other).map_or(&[][..], Vec::as_slice);
                    group.extend([MAIN_SLOT, PORT_SLOT].into_iter().filter(|k| mine.contains(k) || theirs.contains(k)));
                }
                slot.positions = self.kept(slot, &of(&group), false)?;
            }
        }
        Some(())
    }

    /// The other slots a slot touches, in the order they are met.
    fn touching(&self, slot: u8, hexes: &[usize]) -> Vec<u8> {
        let mut found = Vec::new();
        for n in hexes.iter().flat_map(|&h| self.grid.around(h)).flatten() {
            if let Some(o) = self.cells[n].slot()
                && o != slot
                && !found.contains(&o)
            {
                found.push(o);
            }
        }
        found
    }

    /// A slot's positions that neither are nor touch the edge of `hexes` (a port's may where the edge is sea), a road or a river; none
    /// when none is left.
    fn kept(&self, slot: &Slot, hexes: &HashSet<usize>, port: bool) -> Option<Vec<usize>> {
        let edge = |h: usize| hexes.contains(&h) && self.grid.around(h).into_iter().any(|n| n.is_none_or(|n| !hexes.contains(&n)));
        let free = |h: usize| {
            let c = &self.cells[h];
            c.roads() == 0 && c.rivers() == 0 && !(edge(h) && !(port && c.is_open_sea()))
        };
        let ok = |h: &usize| self.with_neighbours(*h).all(free) && (!port || self.sea_around(*h) == PORT_SEA_HEXES);
        let kept: Vec<usize> = slot.positions.iter().copied().filter(ok).collect();
        (!kept.is_empty()).then_some(kept)
    }
}

/// Whether a slot reaches the main slot or the port over the slots it touches, without those of `visited` (which the builder starts with
/// the asking slot's other neighbours but not itself: a path may go back through it).
fn reaches_main(slot: u8, visited: &[u8], touching: &BTreeMap<u8, Vec<u8>>) -> bool {
    if slot == MAIN_SLOT || slot == PORT_SLOT {
        return true;
    }
    if visited.contains(&slot) {
        return false;
    }

    let further = [visited, &[slot]].concat();
    touching.get(&slot).is_some_and(|next| next.iter().any(|&o| reaches_main(o, &further, touching)))
}
