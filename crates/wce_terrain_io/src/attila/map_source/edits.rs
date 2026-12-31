//! Edits of a campaign map's hexes: a town, one of its slots or its port moved, and hexes given to another region. Each leaves a map the
//! builders make the game's files of: what one asks for and can't have is refused, with the reason.
//!
//! A building stands on a hex whose six neighbours are of its slot too, a port's on the shore with two of them at sea
//! ([`super::settlements`]). A town's hexes are joined by its sprawl, and may not narrow or cut the land around them ([`super::zone`]);
//! its roads and trade routes reach the main slot's, a port's sea routes its hexes at sea ([`super::trade_network`]).

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

use super::grid::{Grid, HexRect};
use super::ground::opposite;
use super::map_hex::{Cell, MAIN_SLOT, MapHex, PORT_SLOT, Terrain};
use super::settlements::{Hexes, Settlement, Slot};
use super::zone::{self, Fault};

/// How far from where it would be a slot that doesn't fit is put, in hexes.
const SLOT_REACH: u32 = 10;

/// How many hexes a town's sprawl is widened by at most, for the game to take its zone.
const MOST_WIDENED: usize = 24;

/// How far a road or a sea route is looked for.
const ROUTE_REACH: u32 = 400;

/// Steps' costs: the open, over a river, out of the region.
const STEP: u32 = 2;
const RIVER_STEP: u32 = 30;
const ABROAD: u32 = 4;

/// What of a town is moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    /// All of it but its port.
    Town,
    Port,

    /// One of the slots besides the main one and the port, from 0.
    Slot(usize),
}

/// A region's place in the map's list.
///
/// # Errors
///
/// The map has no such region.
pub fn region_index(m: &MapHex, region: &str) -> Result<u32, String> {
    m.regions().position(|r| r == region).map(|r| r as u32).ok_or_else(|| format!("the map has no region {region}"))
}

/// A region's town, as the map data builder finds it.
#[must_use]
pub fn town(m: &MapHex, region: u32) -> Option<Settlement> {
    let grid = grid(m);
    let mut rect = HexRect::NONE;
    let regions: Vec<usize> = m.cells.iter().map(|c| c.region().map_or(usize::MAX, |r| r as usize)).collect();
    regions.iter().enumerate().filter(|(_, r)| **r == region as usize).for_each(|(h, _)| rect.add((grid.column(h), grid.row(h))));
    if rect.min.0 > rect.max.0 {
        return None;
    }
    Hexes { cells: &m.cells, regions: &regions, grid }.settlement(region as usize, &rect)
}

/// The hex a part of a town is moved by: the one its building stands on.
#[must_use]
pub fn handle(town: &Settlement, part: Part) -> Option<usize> {
    let slot = match part {
        Part::Town => return Some(town.ui_hex()),
        Part::Port => &town.port,
        Part::Slot(i) => town.slots.get(i + 1)?,
    };
    slot.positions.first().or(slot.hexes.first()).copied()
}

/// Moves a part of a region's town so that its building stands on `to`. `stacked`: all the town's slots stand on the main one's hexes (The
/// Dawnless Days' towns). What there is to say of it, if anything.
///
/// # Errors
///
/// Why it can't stand there. The map is then left half changed: this is for a copy.
pub fn move_part(m: &mut MapHex, region: &str, part: Part, to: usize, stacked: bool) -> Result<Option<String>, String> {
    let index = region_index(m, region)?;
    let was = town(m, index).ok_or_else(|| format!("{region} has no town on the map"))?;
    let mut site = Site { grid: grid(m), m, region: index };
    let said = match part {
        Part::Town => site.move_town(&was, to)?,
        Part::Port if was.port.hexes.is_empty() => return Err("it has no port".to_owned()),
        Part::Port => site.move_port(&was, to)?,
        Part::Slot(_) if stacked => return Err("its slots all stand in the town itself: move the town".to_owned()),
        Part::Slot(i) => site.move_slot(&was, i, to)?,
    };

    let now = town(m, index).ok_or("the town would be lost")?;
    let stands = |s: &Slot| !s.positions.is_empty();
    if now.slots.len() != was.slots.len() || !stands(&now.slots[0]) {
        return Err("its slots would not hold together there".to_owned());
    }
    if let Some(i) = (1..now.slots.len()).find(|&i| stands(&was.slots[i]) && !stands(&now.slots[i])) {
        return Err(format!("its slot {i} would have no room"));
    }
    if stands(&was.port) && !stands(&now.port) {
        return Err("its port would be cut off from it".to_owned());
    }
    Ok(said)
}

/// Whether a region (its index) can be given a hex: land to a land region, sea to a sea. A town's land, and its port's, stay with it; the
/// water of a port is any sea's.
#[must_use]
pub fn takes(m: &MapHex, region: u32, hex: usize) -> bool {
    m.cells.get(hex).is_some_and(|c| {
        let of_town = !c.is_sea() && (c.slot().is_some() || c.is_sprawl());
        c.region() != Some(region) && c.is_sea() == (region as usize >= m.land_regions.len()) && !of_town
    })
}

/// Gives hexes to a region: land to a land region, sea to a sea one. Those that can't be are left out, the land of towns among them. How
/// many changed.
///
/// # Errors
///
/// The map has no such region, or another would be left without a hex. The map is then changed: this is for a copy.
pub fn give(m: &mut MapHex, region: &str, hexes: &[usize]) -> Result<usize, String> {
    let index = region_index(m, region)?;
    let mut changed = 0;
    let mut losing: HashSet<u32> = HashSet::new();
    for &h in hexes {
        if takes(m, index, h) {
            losing.extend(m.cells[h].region());
            m.cells[h].set_region(Some(index));
            changed += 1;
        }
    }
    losing.retain(|r| !m.cells.iter().any(|c| c.region() == Some(*r)));
    if let Some(name) = losing.iter().find_map(|r| m.regions().nth(*r as usize)) {
        return Err(format!("{name} would have no hex left"));
    }
    if changed > 0 {
        borders_around(m, hexes);
    }
    Ok(changed)
}

/// The border edges of some hexes and those around them, worked out again.
pub(super) fn borders_around(m: &mut MapHex, hexes: &[usize]) {
    let grid = grid(m);
    let on_map = hexes.iter().filter(|h| **h < m.cells.len());
    let near: HashSet<usize> = on_map.flat_map(|&h| grid.around(h).into_iter().flatten().chain([h])).collect();
    for h in near {
        let around = grid.around(h);
        let other = |i: &usize| around[*i].is_some_and(|n| m.cells[n].region() != m.cells[h].region());
        let edges = (0..6).filter(other).fold(0, |e, i| e | 1 << i);
        m.cells[h].set_borders(edges);
    }
}

pub(super) fn grid(m: &MapHex) -> Grid {
    Grid { width: m.width, height: m.height }
}

/// A town being changed.
pub(super) struct Site<'a> {
    pub m: &'a mut MapHex,
    pub grid: Grid,
    pub region: u32,
}

impl Site<'_> {
    fn move_town(&mut self, was: &Settlement, to: usize) -> Result<Option<String>, String> {
        let from = was.ui_hex();
        let port: HashSet<usize> = was.port.hexes.iter().copied().collect();
        let of_land = |h: &&usize| !self.m.cells[**h].is_sea() && !port.contains(*h);
        let land: Vec<(usize, Option<u8>)> = was.footprint.iter().filter(of_land).map(|&h| (h, self.m.cells[h].slot())).collect();
        self.clear(land.iter().map(|l| l.0));
        if port.is_empty() {
            self.clear(was.footprint.iter().copied());
        } else {
            self.trim_way(&port);
        }

        let flower = self.room(to).map_err(|why| format!("a town needs its hex and the six around it: {why}"))?;
        self.set(&flower, MAIN_SLOT);
        let moved: Vec<(usize, Option<u8>)> = land.iter().filter_map(|&(h, s)| Some((self.grid.shifted(h, from, to)?, s))).collect();
        self.set(&self.still_free(&moved, MAIN_SLOT), MAIN_SLOT);
        // In one piece: what the ground there cuts off from it is not its any more.
        let theirs: HashSet<usize> = self.hexes_of(MAIN_SLOT).into_iter().collect();
        let (mut whole, mut open) = (HashSet::from([to]), vec![to]);
        while let Some(h) = open.pop() {
            open.extend(self.around(h).filter(|n| theirs.contains(n)).filter(|&n| whole.insert(n)));
        }
        self.clear(theirs.difference(&whole).copied());

        let mut elsewhere = 0;
        for (i, slot) in was.slots.iter().enumerate().skip(1) {
            let Some(&stood) = slot.positions.first().or(slot.hexes.first()) else { continue };
            let number = PORT_SLOT + i as u8;
            let theirs = self.still_free(&moved, number);
            let inside = |h: &usize| self.flower(*h).is_some_and(|f| f.iter().all(|n| theirs.contains(n)));
            if theirs.iter().any(inside) {
                self.set(&theirs, number);
            } else {
                let near = self.grid.shifted(stood, from, to).unwrap_or(to);
                let flower = self.nearest_room(near).ok_or_else(|| format!("there is no room near it for its slot {i}"))?;
                self.set(&flower, number);
                elsewhere += 1;
            }
        }
        for h in moved.iter().filter(|m| m.1.is_none()).map(|m| m.0) {
            if self.free(h).is_ok() {
                self.m.cells[h].set_sprawl(true);
            }
        }

        self.join_slots(was.slots.len(), !port.is_empty())?;
        let mut said = vec![];
        if elsewhere > 0 {
            said.push(format!("{elsewhere} of its slots had no room where they would be: they stand beside"));
        }
        if !self.lay_road() {
            said.push("no road reaches it".to_owned());
        }
        // The town is where its first building hex is: with the ground of before under it, that may be another of its hexes.
        if town(self.m, self.region).is_some_and(|t| t.ui_hex() != to) {
            for h in self.hexes_of(MAIN_SLOT).into_iter().filter(|h| !flower.contains(h)) {
                self.m.cells[h].set_slot(None);
            }
        }
        Ok((!said.is_empty()).then(|| said.join("; ")))
    }

    fn move_slot(&mut self, was: &Settlement, i: usize, to: usize) -> Result<Option<String>, String> {
        let slot = was.slots.get(i + 1).ok_or_else(|| format!("it has {} slots", was.slots.len() - 1))?;
        self.clear(slot.hexes.iter().copied());
        let flower = self.room(to).map_err(|why| format!("a slot needs its hex and the six around it: {why}"))?;
        self.set(&flower, PORT_SLOT + 1 + i as u8);
        self.join_slots(was.slots.len(), !was.port.hexes.is_empty())?;
        Ok(None)
    }

    fn move_port(&mut self, was: &Settlement, to: usize) -> Result<Option<String>, String> {
        let water: Vec<usize> = was.footprint.iter().copied().filter(|&h| self.m.cells[h].is_sea()).collect();
        self.clear(was.port.hexes.iter().copied().chain(water));
        self.put_port(to)?;
        self.join_slots(was.slots.len(), true)?;
        Ok((!self.lay_sea_route()).then(|| "no sea route reaches it".to_owned()))
    }

    /// A port's hexes, its building on `to`. The game turns the building to the two hexes at sea, which are next to each other.
    pub fn put_port(&mut self, to: usize) -> Result<(), String> {
        const RULE: &str = "a port stands on the shore, two of the six hexes around it at sea, next to each other";
        let own = |c: &Cell| !c.is_sea() && c.region() == Some(self.region) && c.is_passable();
        let flower = self.flower(to).ok_or(RULE)?;
        let water: Vec<usize> = (0..6).filter(|&i| self.m.cells[flower[i + 1]].is_open_sea()).collect();
        let together = matches!(water[..], [a, b] if b - a == 1 || b - a == 5);
        if !own(&self.m.cells[to]) || !together {
            return Err(RULE.to_owned());
        }
        for &h in &flower {
            let c = &self.m.cells[h];
            if c.slot().is_some() {
                return Err("another slot is there".to_owned());
            }
            if !c.is_open_sea() && !own(c) {
                return Err("all its land has to be its region's, and to be walked on".to_owned());
            }
        }
        self.set(&flower, PORT_SLOT);
        Ok(())
    }

    /// Neither slot nor sprawl.
    fn clear(&mut self, hexes: impl Iterator<Item = usize>) {
        for h in hexes {
            self.m.cells[h].set_slot(None);
            self.m.cells[h].set_sprawl(false);
        }
    }

    pub fn set(&mut self, hexes: &[usize], slot: u8) {
        for &h in hexes {
            self.m.cells[h].set_slot(Some(slot));
            self.m.cells[h].set_sprawl(true);
        }
    }

    pub fn around(&self, h: usize) -> impl Iterator<Item = usize> + use<> {
        self.grid.around(h).into_iter().flatten()
    }

    /// A hex and the six around it.
    fn flower(&self, h: usize) -> Option<[usize; 7]> {
        let mut out = [h; 7];
        for (o, n) in out[1..].iter_mut().zip(self.grid.around(h)) {
            *o = n?;
        }
        Some(out)
    }

    /// Whether a slot can take a hex.
    fn free(&self, h: usize) -> Result<(), &'static str> {
        let c = &self.m.cells[h];
        match () {
            () if c.region() != Some(self.region) => Err("they are not all in its region"),
            () if !c.is_passable() => Err("nobody can walk on some of them"),
            () if c.terrain() != Terrain::Land => Err("they are not all inland"),
            () if c.rivers() != 0 => Err("a river goes through"),
            () if c.slot().is_some() => Err("another slot is there"),
            () => Ok(()),
        }
    }

    /// A moved slot's hexes that it can take.
    fn still_free(&self, moved: &[(usize, Option<u8>)], slot: u8) -> Vec<usize> {
        moved.iter().filter(|(h, s)| *s == Some(slot) && self.free(*h).is_ok()).map(|m| m.0).collect()
    }

    pub fn room(&self, at: usize) -> Result<[usize; 7], String> {
        let flower = self.flower(at).ok_or("it is at the map's edge")?;
        flower.iter().try_for_each(|&h| self.free(h))?;
        Ok(flower)
    }

    pub fn nearest_room(&self, near: usize) -> Option<[usize; 7]> {
        let mut seen = HashSet::from([near]);
        let mut ring = vec![near];
        for _ in 0..=SLOT_REACH {
            if let Some(f) = ring.iter().find_map(|&h| self.room(h).ok()) {
                return Some(f);
            }
            ring = ring.iter().flat_map(|&h| self.around(h)).filter(|&n| seen.insert(n)).collect();
        }
        None
    }

    /// A slot's hexes on the region's land.
    fn hexes_of(&self, slot: u8) -> Vec<usize> {
        let mine = |c: &Cell| c.slot() == Some(slot) && c.region() == Some(self.region);
        self.m.cells.iter().enumerate().filter(|(_, c)| mine(c)).map(|(h, _)| h).collect()
    }

    /// Sprawl from every slot, the port too, to the main one. The game leaves out a slot whose hexes touch no other's, so one that would
    /// be cut off (from the main one for the port, as in all the game's towns, from those joined already for the others) takes the way.
    pub fn join_slots(&mut self, slots: usize, port: bool) -> Result<(), String> {
        let main = self.hexes_of(MAIN_SLOT);
        let mut joined: HashSet<usize> = main.iter().copied().collect();
        for slot in port.then_some(PORT_SLOT).into_iter().chain((1..slots).map(|i| PORT_SLOT + i as u8)) {
            let theirs: HashSet<usize> = self.hexes_of(slot).into_iter().collect();
            if theirs.is_empty() {
                continue;
            }
            let cut_off = !theirs.iter().any(|&h| joined.contains(&h) || self.around(h).any(|n| joined.contains(&n)));
            // To where its building stands: a slot moved in part may be in pieces.
            let stands = |h: &usize| self.flower(*h).is_some_and(|f| f.iter().all(|n| theirs.contains(n)));
            let built: HashSet<usize> = theirs.iter().copied().filter(stands).collect();
            let theirs = if built.is_empty() { theirs } else { built };
            // Over what is the town's already first.
            let step = |c: &Cell| {
                let ok = c.region() == Some(self.region) && !c.is_sea() && c.is_passable();
                ok.then_some(if c.is_sprawl() { 1 } else { STEP })
            };
            let end = |h: usize| theirs.contains(&h);
            let path = if cut_off {
                let from: Vec<usize> = joined.iter().copied().collect();
                let clear = |c: &Cell| step(c).filter(|_| c.slot().is_none_or(|s| s == slot));
                self.path(&from, &clear, &end).or_else(|| self.path(&from, &step, &end))
            } else {
                self.path(&main, &step, &end)
            };
            for h in path.ok_or("no way over its region joins its slots")? {
                self.m.cells[h].set_sprawl(true);
                if cut_off && self.m.cells[h].slot().is_none() {
                    self.m.cells[h].set_slot(Some(slot));
                }
            }
            joined.extend(self.hexes_of(slot));
        }
        self.drop_loose(&main);
        self.widen()
    }

    /// Sprawl where the town's hexes would narrow or cut the land beside them, which the game then has in the town's zone; refused when
    /// that takes too much, or what isn't the town's to have.
    fn widen(&mut self) -> Result<(), String> {
        let mut added = 0;
        while let Some(fault) = town(self.m, self.region).and_then(|t| zone::fault(self.m, self.region, &t)) {
            let more = match &fault {
                Fault::Narrow { outside, .. } => vec![*outside],
                Fault::Cut(a, b) => if a.len() <= b.len() { a } else { b }.clone(),
                Fault::Pieces => vec![],
            };
            added += more.len();
            let theirs = |&h: &usize| self.m.cells[h].region() == Some(self.region) && !self.m.cells[h].is_sprawl();
            if more.is_empty() || added > MOST_WIDENED || !more.iter().all(theirs) {
                return Err(fault.reason().to_owned());
            }
            more.into_iter().for_each(|h| self.m.cells[h].set_sprawl(true));
        }
        Ok(())
    }

    /// Leaves of a port's hexes ashore those around where its building stands: the way to where its town stood goes.
    fn trim_way(&mut self, port: &HashSet<usize>) {
        let flowers = port.iter().filter_map(|&h| self.flower(h)).filter(|f| f.iter().all(|h| port.contains(h)));
        let keep: HashSet<usize> = flowers.flatten().collect();
        if !keep.is_empty() {
            let way: Vec<usize> = port.difference(&keep).copied().filter(|&h| !self.m.cells[h].is_sea()).collect();
            self.clear(way.into_iter());
        }
    }

    /// The pieces of slots that the town's sprawl does not reach are no slots' any more: the town is found from any of them.
    fn drop_loose(&mut self, main: &[usize]) {
        let mut seen: HashSet<usize> = main.iter().copied().collect();
        let mut open = main.to_vec();
        while let Some(h) = open.pop() {
            // From water it only goes on over water.
            let water = |h: usize| self.m.cells[h].is_sea() || !self.m.cells[h].is_passable();
            let own = |n: usize| self.m.cells[n].is_sprawl() && self.m.cells[n].region() == Some(self.region);
            let next = |n: &usize| own(*n) && (!water(h) || water(*n));
            open.extend(self.around(h).filter(next).filter(|&n| seen.insert(n)));
        }
        let mine = |c: &Cell| c.region() == Some(self.region) && c.slot().is_some() && !c.is_sea();
        let loose = (0..self.m.cells.len()).filter(|h| mine(&self.m.cells[*h]) && !seen.contains(h));
        for h in loose.collect::<Vec<_>>() {
            self.m.cells[h].set_slot(None);
            self.m.cells[h].set_sprawl(false);
        }
    }

    /// A road from the main slot to the nearest one, when none goes through it. Whether there is one.
    pub fn lay_road(&mut self) -> bool {
        let main = self.hexes_of(MAIN_SLOT);
        if main.iter().any(|&h| self.m.cells[h].roads() != 0) {
            return true;
        }
        let step = |c: &Cell| {
            let river = if c.rivers() != 0 { RIVER_STEP } else { 0 };
            let abroad = if c.region() == Some(self.region) { 0 } else { ABROAD };
            (c.terrain() == Terrain::Land && c.is_passable()).then_some(STEP + river + abroad)
        };
        let Some(path) = self.path(&main, &step, &|h| self.m.cells[h].roads() != 0) else { return false };
        for (h, d) in self.edges(&path) {
            // The game's maps have a trade route on every road.
            let c = &mut self.m.cells[h];
            c.set_roads(c.roads() | 1 << d);
            c.set_trade_routes(c.trade_routes() | 1 << d);
        }
        true
    }

    /// A sea route from the port to the nearest one. Whether there is one.
    pub fn lay_sea_route(&mut self) -> bool {
        let port: HashSet<usize> = self
            .hexes_of(PORT_SLOT)
            .into_iter()
            .flat_map(|h| self.around(h))
            .filter(|&n| self.m.cells[n].slot() == Some(PORT_SLOT) && self.m.cells[n].is_open_sea())
            .collect();
        let from: Vec<usize> = port.iter().copied().collect();
        let taken = |h: usize| self.m.cells[h].is_open_sea() && !port.contains(&h) && self.m.cells[h].trade_routes() != 0;
        let Some(path) = self.path(&from, &|c| c.is_open_sea().then_some(STEP), &taken) else { return false };
        for (h, d) in self.edges(&path) {
            let c = &mut self.m.cells[h];
            c.set_trade_routes(c.trade_routes() | 1 << d);
        }
        true
    }

    /// The edges a path crosses, each from both of its hexes.
    fn edges(&self, path: &[usize]) -> Vec<(usize, usize)> {
        let direction = |a: usize, b: usize| self.grid.around(a).iter().position(|n| *n == Some(b));
        path.windows(2)
            .filter_map(|p| Some((p[0], p[1], direction(p[0], p[1])?)))
            .flat_map(|(a, b, d)| [(a, d), (b, opposite(d))])
            .collect()
    }

    /// The cheapest path from any of `from` to a hex that is an `end`, both included; `step`: what going onto a hex costs, if one can.
    fn path(&self, from: &[usize], step: &dyn Fn(&Cell) -> Option<u32>, end: &dyn Fn(usize) -> bool) -> Option<Vec<usize>> {
        let mut best: HashMap<usize, (u32, usize)> = from.iter().map(|&h| (h, (0, h))).collect();
        let mut open: BinaryHeap<Reverse<(u32, usize)>> = from.iter().map(|&h| Reverse((0, h))).collect();
        while let Some(Reverse((cost, h))) = open.pop() {
            if best[&h].0 < cost {
                continue;
            }
            if end(h) {
                let mut path = vec![h];
                while let Some(&(_, before)) = path.last().and_then(|h| best.get(h)).filter(|b| Some(&b.1) != path.last()) {
                    path.push(before);
                }
                path.reverse();
                return Some(path);
            }
            if cost > ROUTE_REACH * STEP {
                break;
            }
            for n in self.around(h) {
                let Some(more) = step(&self.m.cells[n]) else { continue };
                if best.get(&n).is_none_or(|b| cost + more < b.0) {
                    best.insert(n, (cost + more, h));
                    open.push(Reverse((cost + more, n)));
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 30 by 30: the columns from 24 on are sea; region `a` to the row 19 with a town at 8, 8, its slot at 11, 8, and a road along the row
    /// 15; `b` north of it.
    fn map() -> MapHex {
        let mut m = MapHex { width: 30, height: 30, land_regions: vec!["a".into(), "b".into()], ..MapHex::default() };
        m.sea_regions = vec!["sea".into()];
        m.cells = vec![Cell::default(); 900];
        for (h, c) in m.cells.iter_mut().enumerate() {
            let sea = h % 30 >= 24;
            c.set_region(Some(if sea { 2 } else { u32::from(h / 30 >= 20) }));
            c.set_terrain(match h % 30 {
                23 => Terrain::Beach,
                _ if sea => Terrain::Sea,
                _ => Terrain::Land,
            });
        }
        let mut s = Site { grid: grid(&m), m: &mut m, region: 0 };
        for (at, slot) in [((8, 8), MAIN_SLOT), ((11, 8), PORT_SLOT + 1)] {
            let f = s.flower(s.grid.at(at.0, at.1)).unwrap();
            s.set(&f, slot);
        }
        let row: Vec<usize> = (0..24).map(|c| s.grid.at(c, 15)).collect();
        for (h, d) in s.edges(&row) {
            let c = &mut s.m.cells[h];
            c.set_roads(c.roads() | 1 << d);
        }
        m.update_borders();
        m
    }

    /// Whether the slots' hexes all touch, those of a port the main one's.
    fn in_one_piece(m: &MapHex) -> bool {
        let t = town(m, 0).unwrap();
        let g = grid(m);
        let touch = |a: &Slot, b: &Slot| a.hexes.iter().any(|&h| g.around(h).into_iter().flatten().any(|n| b.hexes.contains(&n)));
        let mut joined = vec![&t.slots[0]];
        let mut left: Vec<&Slot> = t.slots[1..].iter().filter(|s| !s.hexes.is_empty()).collect();
        while let Some(i) = left.iter().position(|s| joined.iter().any(|j| touch(s, j))) {
            joined.push(left.remove(i));
        }
        left.is_empty() && (t.port.hexes.is_empty() || touch(&t.port, &t.slots[0]))
    }

    #[test]
    fn a_town_goes_with_its_slots_and_gets_a_road() {
        let mut m = map();
        let to = grid(&m).at(15, 10);
        assert_eq!(move_part(&mut m, "a", Part::Town, to, false), Ok(None));
        let t = town(&m, 0).unwrap();
        assert_eq!((t.ui_hex(), t.slots.len()), (to, 2));
        assert!(handle(&t, Part::Slot(0)).is_some());
        assert!(in_one_piece(&m));
        assert!(t.slots[0].hexes.iter().any(|&h| m.cells[h].roads() != 0 && m.cells[h].trade_routes() != 0));
        assert_eq!(m.cells.iter().filter(|c| c.slot() == Some(MAIN_SLOT)).count(), 7);

        // In another region, in the sea, on the shore.
        for at in [(8, 21), (25, 5), (23, 5)] {
            let mut n = m.clone();
            let at = grid(&m).at(at.0, at.1);
            assert!(move_part(&mut n, "a", Part::Town, at, false).is_err(), "{at}");
        }
    }

    #[test]
    fn a_slot_is_joined_to_its_town_wherever_it_goes() {
        let mut m = map();
        let to = grid(&m).at(3, 3);
        assert_eq!(move_part(&mut m, "a", Part::Slot(0), to, false), Ok(None));
        let t = town(&m, 0).unwrap();
        assert_eq!((handle(&t, Part::Slot(0)), t.ui_hex()), (Some(to), grid(&m).at(8, 8)));
        assert!(in_one_piece(&m));
        assert!(move_part(&mut m.clone(), "a", Part::Slot(0), t.ui_hex(), false).is_err());
        assert!(move_part(&mut m.clone(), "a", Part::Slot(1), to, false).is_err());
        assert!(move_part(&mut m, "a", Part::Port, to, false).is_err());
    }

    #[test]
    fn a_port_stands_on_the_shore() {
        let mut m = map();
        let g = grid(&m);
        assert_eq!(move_part(&mut m, "a", Part::Town, g.at(17, 8), false), Ok(None));
        let mut s = Site { grid: g, m: &mut m, region: 0 };
        s.put_port(g.at(23, 6)).unwrap();
        s.join_slots(2, true).unwrap();
        let route = g.at(28, 12);
        m.cells[route].set_trade_routes(1);
        let to = g.at(23, 11);
        assert_eq!(move_part(&mut m, "a", Part::Port, to, false), Ok(None));
        let t = town(&m, 0).unwrap();
        assert_eq!((t.port.positions.clone(), t.dock.is_some()), (vec![to], true));
        assert_ne!(m.cells[route].trade_routes(), 1);
        assert!(in_one_piece(&m));

        // The way to where the town stood goes.
        assert_eq!(move_part(&mut m, "a", Part::Town, g.at(17, 11), false), Ok(None));
        let t = town(&m, 0).unwrap();
        assert_eq!(t.port.positions, vec![to]);
        assert!(in_one_piece(&m) && t.port.hexes.iter().all(|h| h % 30 > 16));

        // By a cliff too, as two of The Dawnless Days'.
        let mut cliff = m.clone();
        cliff.cells[g.at(23, 8)].set_terrain(Terrain::Cliff);
        assert!(move_part(&mut cliff, "a", Part::Port, g.at(23, 9), false).is_ok());
        for at in [(20, 11), (24, 11)] {
            assert!(move_part(&mut m.clone(), "a", Part::Port, g.at(at.0, at.1), false).is_err());
        }
    }

    #[test]
    fn a_town_leaves_no_narrow_way() {
        let g = grid(&map());
        let walls =
            |m: &mut MapHex, column: u32, rows: std::ops::Range<u32>| rows.for_each(|r| m.cells[g.at(column, r)].set_passable(false));
        let check = |m: &MapHex| zone::fault(m, 0, &town(m, 0).unwrap());

        // Open land on both sides of the hex between the town and a wall: the town takes it.
        let mut m = map();
        assert_eq!(check(&m), None);
        walls(&mut m, 5, 7..9);
        assert!(matches!(check(&m), Some(Fault::Narrow { .. })));
        let before = town(&m, 0).unwrap().footprint.len();
        Site { grid: g, m: &mut m, region: 0 }.widen().unwrap();
        assert_eq!(check(&m), None);
        assert!(town(&m, 0).unwrap().footprint.len() > before);

        // Walls up to the region's ends: it is in two with the town between them, and neither side is small enough to take.
        let mut m = map();
        walls(&mut m, 8, 0..7);
        walls(&mut m, 8, 10..20);
        assert!(matches!(check(&m), Some(Fault::Cut(..))));
        assert!(Site { grid: g, m: &mut m, region: 0 }.widen().is_err());
    }

    #[test]
    fn hexes_are_given_but_for_a_towns_and_the_sea() {
        let mut m = map();
        let g = grid(&m);
        let hexes = [g.at(8, 19), g.at(8, 8), g.at(25, 10)];
        assert_eq!(give(&mut m, "b", &hexes), Ok(1));
        assert_eq!(m.cells[hexes[0]].region(), Some(1));
        let mut again = m.clone();
        again.update_borders();
        assert_eq!(again, m);
        assert!(give(&mut m, "c", &hexes).is_err());
    }
}
