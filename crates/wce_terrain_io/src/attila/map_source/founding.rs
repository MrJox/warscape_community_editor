//! Regions with a town put on a campaign map, and taken off it. A new one takes the land around its town that is nearer to it than to any
//! other, whoever has it; its slots and its port are put where they fit the nearest, to be moved from there ([`super::edits`]). The land of
//! one that goes is another's.

use std::collections::{BTreeMap, HashSet, VecDeque};

use super::edits::{Site, borders_around, give, grid, region_index, town};
use super::ground::opposite;
use super::map_hex::{MAIN_SLOT, MapHex, PORT_SLOT, Terrain};

/// How far from its town a new region has land, in hexes.
const LAND_REACH: u32 = 12;

/// The regions the lookup images and the game's files have numbers for, the seas counted.
const MOST_REGIONS: usize = 256;

/// A region to put on the map.
#[derive(Clone, Copy, Debug)]
pub struct New<'a> {
    pub region: &'a str,

    /// Red, green, blue.
    pub colour: [u8; 3],

    /// The hex its town stands on.
    pub at: usize,

    /// Its slots besides the main one, a port taking the place of one; none where they all stand on the main one's hexes.
    pub slots: usize,

    /// Whether it has one, where its land has a shore for it.
    pub port: bool,
}

/// What was put there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Founded {
    pub port: bool,

    /// What there is to say of it.
    pub notes: Vec<String>,
}

/// Puts a region with its town on the map.
///
/// # Errors
///
/// Why it can't be there. The map is then left half changed: this is for a copy.
pub fn found(m: &mut MapHex, new: &New) -> Result<Founded, String> {
    if m.region_count() >= MOST_REGIONS {
        return Err(format!("the map has {MOST_REGIONS} regions with its seas, the most the game takes"));
    }
    if region_index(m, new.region).is_ok() {
        return Err(format!("the map has a region {} already", new.region));
    }
    let g = grid(m);
    let c = m.cells.get(new.at).ok_or("off the map")?;
    if c.terrain() != Terrain::Land || !c.is_passable() {
        return Err("a town stands inland, where one can walk".to_owned());
    }
    if g.around(new.at).into_iter().flatten().chain([new.at]).any(|h| m.cells[h].slot().is_some() || m.cells[h].is_sprawl()) {
        return Err("another town is there".to_owned());
    }

    let land = land_around(m, new.at);
    insert_region(m, new.region, new.colour);
    give(m, new.region, &land)?;
    let region = region_index(m, new.region)?;

    let mut out = Founded::default();
    let mut site = Site { grid: g, m, region };
    let flower = site.room(new.at).map_err(|why| format!("a town needs its hex and the six around it: {why}"))?;
    site.set(&flower, MAIN_SLOT);
    if new.port {
        out.port = put_nearest_port(&mut site, &land, new.at);
        if !out.port {
            out.notes.push("its land has no shore for a port".to_owned());
        }
    }
    let slots = if out.port { new.slots.saturating_sub(1) } else { new.slots };
    let mut placed = 0;
    while placed < slots {
        let Some(f) = site.nearest_room(new.at) else { break };
        placed += 1;
        site.set(&f, PORT_SLOT + placed as u8);
    }
    if placed < slots {
        out.notes.push(format!("there is room for {placed} of its {slots} slots"));
    }

    site.join_slots(placed + 1, out.port)?;
    if !site.lay_road() {
        out.notes.push("no road reaches it".to_owned());
    }
    if out.port && !site.lay_sea_route() {
        out.notes.push("no sea route reaches its port".to_owned());
    }

    let t = town(m, region).ok_or("the town would be lost")?;
    let missing = t.slots.iter().take(placed + 1).any(|s| s.positions.is_empty()) || t.slots.len() != placed + 1;
    if missing || out.port == t.port.positions.is_empty() {
        return Err("its slots would not hold together there".to_owned());
    }
    Ok(out)
}

/// The land a new town takes: what is reached from it and nearer to it than to any other town, but for theirs.
fn land_around(m: &MapHex, at: usize) -> Vec<usize> {
    let g = grid(m);
    let main = |h: &usize| m.cells[*h].slot() == Some(MAIN_SLOT) && !m.cells[*h].is_sea() && g.distance(*h, at) <= 2 * LAND_REACH;
    let towns: Vec<usize> = (0..m.cells.len()).filter(main).collect();
    let ours = |h: usize| {
        let (c, off) = (&m.cells[h], g.distance(h, at));
        let free = !c.is_sea() && c.slot().is_none() && !c.is_sprawl();
        free && off <= LAND_REACH && towns.iter().all(|&t| g.distance(h, t) > off)
    };
    let mut seen = HashSet::from([at]);
    let mut open = VecDeque::from([at]);
    while let Some(h) = open.pop_front() {
        // Up to the mountains, not over them.
        if m.cells[h].is_passable() {
            open.extend(g.around(h).into_iter().flatten().filter(|&n| ours(n) && seen.insert(n)));
        }
    }
    let mut out: Vec<usize> = seen.into_iter().collect();
    out.sort_unstable();
    out
}

/// A port on the nearest shore one can walk to over the region's land. Whether there is one.
fn put_nearest_port(site: &mut Site, land: &[usize], from: usize) -> bool {
    let land: HashSet<usize> = land.iter().copied().collect();
    let mut seen = HashSet::from([from]);
    let mut open = VecDeque::from([from]);
    while let Some(h) = open.pop_front() {
        if site.put_port(h).is_ok() {
            return true;
        }
        let walked = |n: &usize| land.contains(n) && site.m.cells[*n].is_passable();
        let next: Vec<usize> = site.around(h).filter(walked).filter(|&n| seen.insert(n)).collect();
        open.extend(next);
    }
    false
}

/// A region after the other land ones: the seas' numbers go up by one.
fn insert_region(m: &mut MapHex, region: &str, [r, g, b]: [u8; 3]) {
    let index = m.land_regions.len();
    m.land_regions.push(region.to_owned());
    m.land_colours.resize(index, 0);
    m.land_colours.push(u32::from_be_bytes([0xFF, r, g, b]));
    for c in &mut m.cells {
        if let Some(r) = c.region().filter(|r| *r as usize >= index) {
            c.set_region(Some(r + 1));
        }
    }
}

/// The land regions a region touches, with how many of its hexes' edges it shares with each.
#[must_use]
pub fn neighbours(m: &MapHex, region: &str) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    let Ok(index) = region_index(m, region) else { return out };
    let g = grid(m);
    for (h, _) in m.cells.iter().enumerate().filter(|(_, c)| c.region() == Some(index)) {
        for n in g.around(h).into_iter().flatten().filter_map(|n| m.cells[n].region()).filter(|n| *n != index) {
            if let Some(name) = m.land_regions.get(n as usize) {
                *out.entry(name.clone()).or_default() += 1;
            }
        }
    }
    out
}

/// Takes a region off the map with its town, its land being `heir`'s.
///
/// # Errors
///
/// The map has no such regions, or they are not two of land.
pub fn unfound(m: &mut MapHex, region: &str, heir: &str) -> Result<(), String> {
    let (index, to) = (region_index(m, region)?, region_index(m, heir)?);
    let land = |i: u32| (i as usize) < m.land_regions.len();
    if index == to || !land(index) || !land(to) {
        return Err(format!("{heir} can't have the land of {region}"));
    }

    if let Some(t) = town(m, index) {
        let docks: Vec<usize> = t.footprint.iter().copied().filter(|&h| m.cells[h].is_sea()).collect();
        for h in t.footprint {
            m.cells[h].set_slot(None);
            m.cells[h].set_sprawl(false);
        }
        docks.into_iter().for_each(|h| drop_sea_route(m, h));
    }
    let theirs: Vec<usize> = (0..m.cells.len()).filter(|&h| m.cells[h].region() == Some(index)).collect();
    for &h in &theirs {
        let c = &mut m.cells[h];
        if !c.is_sea() {
            c.set_slot(None);
            c.set_sprawl(false);
        }
        c.set_region(Some(to));
    }

    m.land_regions.remove(index as usize);
    if (index as usize) < m.land_colours.len() {
        m.land_colours.remove(index as usize);
    }
    for c in &mut m.cells {
        if let Some(r) = c.region().filter(|r| *r > index) {
            c.set_region(Some(r - 1));
        }
    }
    borders_around(m, &theirs);
    Ok(())
}

/// Takes away the sea route that ends in a hex, up to where another joins it.
fn drop_sea_route(m: &mut MapHex, from: usize) {
    let g = grid(m);
    let mut h = from;
    while m.cells[h].is_sea() && m.cells[h].slot().is_none() && m.cells[h].trade_routes().count_ones() == 1 {
        let d = m.cells[h].trade_routes().trailing_zeros() as usize;
        m.cells[h].set_trade_routes(0);
        let Some(next) = g.around(h)[d] else { return };
        let edges = m.cells[next].trade_routes() & !(1 << opposite(d));
        m.cells[next].set_trade_routes(edges);
        h = next;
    }
}

#[cfg(test)]
mod tests {
    use super::super::edits::{Part, handle, move_part};
    use super::super::map_hex::Cell;
    use super::*;

    /// 40 by 30: the column 33 is beach, those from 34 on are sea, with a route along the column 38; region `a`, all the land, has its
    /// town at 5, 15, and a road along the row 12.
    fn map() -> MapHex {
        let mut m = MapHex { width: 40, height: 30, land_regions: vec!["a".into()], ..MapHex::default() };
        m.sea_regions = vec!["sea".into()];
        (m.land_colours, m.sea_colours) = (vec![1], vec![2]);
        m.cells = vec![Cell::default(); 1200];
        for (h, c) in m.cells.iter_mut().enumerate() {
            let sea = h % 40 >= 34;
            c.set_region(Some(u32::from(sea)));
            c.set_terrain(match h % 40 {
                33 => Terrain::Beach,
                _ if sea => Terrain::Sea,
                _ => Terrain::Land,
            });
            c.set_roads(if h / 40 == 12 && !sea { 1 } else { 0 });
            c.set_trade_routes(if h % 40 == 38 { 0b1001 } else { 0 });
        }
        let at = grid(&m).at(5, 15);
        let mut s = Site { grid: grid(&m), m: &mut m, region: 0 };
        let f = s.room(at).unwrap();
        s.set(&f, MAIN_SLOT);
        m.update_borders();
        m
    }

    fn new(m: &MapHex, at: (u32, u32), slots: usize, port: bool) -> New<'static> {
        New { region: "b", colour: [1, 2, 3], at: grid(m).at(at.0, at.1), slots, port }
    }

    #[test]
    fn a_town_takes_the_land_around_it_and_gives_it_back() {
        let before = map();
        let mut m = before.clone();
        let spec = new(&m, (28, 16), 3, true);
        let said = found(&mut m, &spec).unwrap();
        assert_eq!(said, Founded { port: true, notes: vec![] });
        assert_eq!((m.land_regions.clone(), m.land_colours[1]), (vec!["a".to_owned(), "b".to_owned()], 0xFF01_0203));
        let t = town(&m, 1).unwrap();
        assert_eq!((t.ui_hex(), t.slots.len(), t.dock.is_some()), (spec.at, 3, true));
        assert!(t.slots.iter().chain([&t.port]).all(|s| !s.positions.is_empty()));
        assert!(t.slots[0].hexes.iter().any(|&h| m.cells[h].roads() != 0));

        // The land: none beyond its reach, the sea still the sea's.
        let g = grid(&m);
        assert!((0..m.cells.len()).all(|h| (m.cells[h].region() != Some(1)) || g.distance(h, spec.at) <= LAND_REACH));
        assert!(m.cells.iter().all(|c| c.is_sea() == (c.region() == Some(2))));
        let mut again = m.clone();
        again.update_borders();
        assert_eq!(again, m);
        assert_eq!(neighbours(&m, "b").keys().collect::<Vec<_>>(), ["a"]);

        // Its slots are moved as any town's.
        let slot = handle(&t, Part::Slot(0)).unwrap();
        assert!(move_part(&mut m.clone(), "b", Part::Slot(0), g.shifted(slot, spec.at, g.at(25, 20)).unwrap(), false).is_ok());

        // Only the road it laid stays.
        unfound(&mut m, "b", "a").unwrap();
        let bare = |m: &MapHex| {
            let mut m = m.clone();
            m.cells.iter_mut().filter(|c| !c.is_sea()).for_each(|c| {
                c.set_roads(0);
                c.set_trade_routes(0);
            });
            m
        };
        assert_eq!(bare(&m), bare(&before));
    }

    #[test]
    fn where_a_town_can_not_be() {
        let m = map();
        for at in [(36, 5), (5, 16), (33, 5)] {
            assert!(found(&mut m.clone(), &new(&m, at, 3, false)).is_err(), "{at:?}");
        }
        // Far from the shore: no port, and as many slots as without one.
        let mut far = m.clone();
        let said = found(&mut far, &new(&m, (14, 20), 3, true)).unwrap();
        assert_eq!((said.port, said.notes.len(), town(&far, 1).unwrap().slots.len()), (false, 1, 4));
        assert!(unfound(&mut far, "b", "sea").is_err() && unfound(&mut far, "b", "b").is_err());
    }
}
