//! Which hexes of a campaign map can be reached from which: the bridges with their two ends, the bodies of land and sea (the "high-level
//! connectivity index"), the beaches that lead from one to the other, and the tile groups (a body's hexes of one region) the pathfinder
//! plans over.
//!
//! Ported from CAIME's `BridgesGenerator`, `HLCIGenerator`, `BeachesGenerator`, `TileGroupsGenerator` and `BordersGenerator` (see
//! THIRD_PARTY.md).

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use super::ground::{Ground, opposite};

/// How many bridges, bodies and tile groups the file's numbers hold.
const MAX_BRIDGES: usize = 127;
const MAX_BODIES: usize = 255;
const MAX_TILE_GROUPS: usize = 1 << 12;

/// The hexes a bridge ends at, on each of its two sides.
pub type Bridge = [Vec<usize>; 2];

/// A map's bridges.
#[derive(Debug)]
pub struct Bridges {
    pub bridges: Vec<Bridge>,

    /// The bridge and side of the hexes at an end.
    pub ends: HashMap<usize, (usize, usize)>,
}

impl Bridges {
    /// # Errors
    ///
    /// More bridges than the file holds.
    pub fn new(g: &Ground, order: &[u32]) -> Result<Self, String> {
        let mut bridges: Vec<Bridge> = spans(g).iter().map(|span| ends(g, span, order)).collect();
        bridges.sort_by_key(|b| b[1].iter().map(|&h| order[h]).min());
        if bridges.len() > MAX_BRIDGES {
            return Err(format!("the map has {} bridges, and pathfinding.ppd holds up to {MAX_BRIDGES}", bridges.len()));
        }

        let mut ends = HashMap::new();
        for (b, bridge) in bridges.iter().enumerate() {
            for (side, hexes) in bridge.iter().enumerate() {
                ends.extend(hexes.iter().map(|&h| (h, (b, side))));
            }
        }
        Ok(Self { bridges, ends })
    }

    /// The hexes across the bridge from one at its end.
    #[must_use]
    pub fn across(&self, h: usize) -> &[usize] {
        self.ends.get(&h).map_or(&[], |&(b, side)| &self.bridges[b][1 - side])
    }
}

/// Every bridge's own hexes.
fn spans(g: &Ground) -> Vec<Vec<usize>> {
    let mut seen = vec![false; g.count()];
    let mut out = Vec::new();
    for start in 0..g.count() {
        if seen[start] || !g.cells[start].is_bridge() {
            continue;
        }

        seen[start] = true;
        let mut span = vec![start];
        let mut next = 0;
        while let Some(&h) = span.get(next) {
            next += 1;
            for (_, n) in g.neighbours(h) {
                if g.cells[n].is_bridge() && !std::mem::replace(&mut seen[n], true) {
                    span.push(n);
                }
            }
        }
        out.push(span);
    }
    out
}

/// The order a flood over the land, crossing the bridges it meets, reaches its hexes ([`u32::MAX`]: not reached). It decides which side
/// of a bridge is the near one, and the order of the hexes along the regions' borders.
#[must_use]
pub fn flood_order(g: &Ground) -> Vec<u32> {
    let mut order = vec![u32::MAX; g.count()];
    let mut walked = vec![false; g.count()];
    let mut next = 0;
    let mut reach = |order: &mut Vec<u32>, open: &mut VecDeque<usize>, h: usize| {
        if order[h] == u32::MAX {
            order[h] = next;
            next += 1;
            open.push_back(h);
        }
    };
    let land = |h: usize| g.passable_land(h) || g.bridge_cliff[h];
    let mut open = VecDeque::new();
    for seed in 0..g.count() {
        if !land(seed) || order[seed] != u32::MAX {
            continue;
        }

        reach(&mut order, &mut open, seed);
        while let Some(h) = open.pop_front() {
            for (_, n) in g.neighbours(h) {
                if land(n) {
                    reach(&mut order, &mut open, n);
                } else if g.cells[n].is_bridge() && !walked[n] {
                    walked[n] = true;
                    let mut span = VecDeque::from([n]);
                    while let Some(b) = span.pop_front() {
                        for (_, n) in g.neighbours(b) {
                            if g.cells[n].is_bridge() {
                                if !std::mem::replace(&mut walked[n], true) {
                                    span.push_back(n);
                                }
                            } else if g.coast(n) || g.bridge_cliff[n] {
                                reach(&mut order, &mut open, n);
                            }
                        }
                    }
                }
            }
        }
    }
    order
}

/// A bridge's two ends, the far one first, each in the order the file has them.
fn ends(g: &Ground, span: &[usize], order: &[u32]) -> Bridge {
    let coast = span.iter().flat_map(|&h| g.neighbours(h)).map(|n| n.1).filter(|&n| g.coast(n) && order[n] != u32::MAX);
    let Some(near) = coast.min_by_key(|&n| order[n]) else { return Bridge::default() };

    // The coast's hexes as a walk over the bridge from the near side meets them.
    let mut walk: Vec<usize> = g.neighbours(near).map(|n| n.1).find(|&n| g.cells[n].is_bridge()).into_iter().collect();
    let mut coast = vec![near];
    let mut next = 0;
    while let Some(&b) = walk.get(next) {
        next += 1;
        for (_, n) in g.neighbours(b) {
            let list = if g.cells[n].is_bridge() { &mut walk } else { &mut coast };
            if (g.cells[n].is_bridge() || g.coast(n)) && !list.contains(&n) {
                list.push(n);
            }
        }
    }

    // The far side grows from the last met, the near one from the last left.
    let mut side = || coast.pop().map(|h| grow(g, h, &mut coast)).unwrap_or_default();
    [side(), side()]
}

/// The hexes of `pool` joined to `start`, each time the last in the pool that touches those taken; they leave the pool.
fn grow(g: &Ground, start: usize, pool: &mut Vec<usize>) -> Vec<usize> {
    let mut taken = vec![start];
    while let Some(i) = pool.iter().rposition(|&p| g.neighbours(p).any(|n| taken.contains(&n.1))) {
        taken.push(pool.remove(i));
    }
    taken
}

/// The bodies of land and sea units move within, 1 upwards (0: none, an impassable hex), bridges crossed.
#[derive(Debug)]
pub struct Bodies {
    pub of_hex: Vec<u8>,

    /// The land and sea bodies that share a coast, as they are met.
    pub pairs: Vec<(u8, u8)>,
}

impl Bodies {
    /// # Errors
    ///
    /// More bodies than the file holds.
    pub fn new(g: &Ground, bridges: &Bridges) -> Result<Self, String> {
        let land = |h: usize| g.passable_land(h) || g.bridge_cliff[h];
        let mut of_hex = vec![0u8; g.count()];
        let mut count = 0;
        for start in 0..g.count() {
            if of_hex[start] != 0 || !g.cells[start].is_passable() {
                continue;
            }
            if count == MAX_BODIES {
                return Err(format!(
                    "the map's land and sea are in more than {MAX_BODIES} separate bodies, which is all pathfinding.ppd holds"
                ));
            }

            count += 1;
            let body = count as u8;
            of_hex[start] = body;
            let mut open = VecDeque::from([start]);
            while let Some(h) = open.pop_front() {
                let across = if g.bridge_cliff[h] { bridges.across(h).first().copied() } else { None };
                let near = g.neighbours(h).map(|n| n.1).filter(|&n| land(h) && land(n) || g.passable_sea(h) && g.passable_sea(n));
                for n in near.chain(across) {
                    if of_hex[n] == 0 {
                        of_hex[n] = body;
                        open.push_back(n);
                    }
                }
            }
        }

        let mut pairs = Vec::new();
        let mut seen = HashSet::new();
        for h in (0..g.count()).filter(|&h| g.coast(h) && of_hex[h] != 0) {
            for (_, n) in g.neighbours(h) {
                let (a, b) = (of_hex[h], of_hex[n]);
                if b != 0 && a != b && g.cells[h].is_sea() != g.cells[n].is_sea() && seen.insert((a.min(b), a.max(b))) {
                    pairs.push((a, b));
                }
            }
        }
        Ok(Self { of_hex, pairs })
    }
}

/// Hexes with the edges of each that matter.
pub type EdgeList = Vec<(usize, u8)>;

/// Where units board and land between a body of land and one of sea.
#[derive(Clone, Debug, Default)]
pub struct Beach {
    pub land: u8,
    pub sea: u8,
    pub boarding: EdgeList,
    pub landing: EdgeList,
}

/// A list of hexes' edges, a hex once.
#[derive(Clone, Default)]
struct Edges {
    list: EdgeList,
    at: HashMap<usize, usize>,
}

impl Edges {
    fn add(&mut self, h: usize, direction: usize) {
        let i = *self.at.entry(h).or_insert_with(|| {
            self.list.push((h, 0));
            self.list.len() - 1
        });
        self.list[i].1 |= 1 << direction;
    }
}

/// Every pair of bodies' beaches, by the pair.
#[must_use]
pub fn beaches(g: &Ground, bodies: &Bodies) -> Vec<Beach> {
    let mut lists = vec![[Edges::default(), Edges::default()]; bodies.pairs.len()];
    let pair: HashMap<(u8, u8), usize> = bodies.pairs.iter().enumerate().map(|(i, &p)| (p, i)).collect();
    let inland = |n: usize| !g.cells[n].is_sea() && !g.coast(n);
    for h in (0..g.count()).filter(|&h| g.coast(h)) {
        let near: Vec<(usize, usize)> = g.neighbours(h).filter(|n| g.cells[n.1].is_passable()).collect();
        let bridge = near.iter().any(|n| g.cells[n.1].is_sea() && g.cells[n.1].is_bridge());
        if g.cliff(h) && !bridge {
            continue;
        }

        let bodies_of = |keep: &dyn Fn(usize) -> bool| {
            let mut out = Vec::new();
            for b in near.iter().filter(|n| keep(n.1)).map(|n| bodies.of_hex[n.1]) {
                if !out.contains(&b) {
                    out.push(b);
                }
            }
            out
        };
        let (lands, seas) = (bodies_of(&inland), bodies_of(&|n| g.cells[n].is_sea()));
        for &(d, n) in &near {
            let sea = g.cells[n].is_sea();
            if !sea && (!inland(n) || bridge) {
                continue;
            }

            let own = bodies.of_hex[n];
            for &other in if sea { &lands } else { &seas } {
                let Some(&i) = pair.get(&if sea { (other, own) } else { (own, other) }) else { continue };
                let [boarding, landing] = &mut lists[i];
                let (from, to) = if sea { (landing, boarding) } else { (boarding, landing) };
                from.add(n, opposite(d));
                to.add(h, d);
            }
        }
    }

    let mut out: Vec<Beach> = bodies
        .pairs
        .iter()
        .zip(lists)
        .map(|(&(land, sea), [boarding, landing])| Beach { land, sea, boarding: boarding.list, landing: landing.list })
        .collect();
    out.sort_by_key(|b| (b.land, b.sea));
    out
}

/// The tile groups: the body and region of each, and the group of every hex.
pub struct TileGroups {
    pub groups: Vec<(u8, u32)>,
    pub of_hex: Vec<u16>,
}

impl TileGroups {
    /// # Errors
    ///
    /// More groups than the file holds.
    pub fn new(g: &Ground, bodies: &Bodies) -> Result<Self, String> {
        let mut groups = Vec::new();
        let mut index = HashMap::new();
        let of_hex = (0..g.count())
            .map(|h| {
                let key = (bodies.of_hex[h], g.regions[h]);
                *index.entry(key).or_insert_with(|| {
                    groups.push(key);
                    groups.len() - 1
                }) as u16
            })
            .collect();
        if groups.len() > MAX_TILE_GROUPS {
            return Err(format!("the regions are in {} separate pieces, and pathfinding.ppd holds up to {MAX_TILE_GROUPS}", groups.len()));
        }

        Ok(Self { groups, of_hex })
    }

    /// The hexes one leaves a group from, group by group.
    #[must_use]
    pub fn rims(&self, g: &Ground) -> Vec<Vec<usize>> {
        let mut out = vec![Vec::new(); self.groups.len()];
        for h in (0..g.count()).filter(|&h| g.open(h)) {
            if g.neighbours(h).any(|(_, n)| g.open(n) && self.of_hex[n] != self.of_hex[h]) {
                out[usize::from(self.of_hex[h])].push(h);
            }
        }
        out
    }
}

/// Per land region, the hexes outside it one enters it from, and by which edges, as the land's flood meets them.
#[must_use]
pub fn region_entries(g: &Ground, order: &[u32]) -> Vec<EdgeList> {
    let plain = |h: usize| g.passable_land(h) && !g.coast(h);
    let near_plain = |h: usize| !g.coast(h) && (g.cells[h].is_passable() || g.neighbours(h).any(|n| plain(n.1)));

    // The hexes past each region's border, as they are met from inside.
    let mut outside: Vec<(Vec<usize>, BTreeSet<usize>)> = vec![Default::default(); g.hex.land_regions.len()];
    let mut hexes: Vec<usize> = (0..g.count()).filter(|&h| plain(h)).collect();
    hexes.sort_unstable_by_key(|&h| order[h]);
    for h in hexes {
        let region = g.regions[h];
        let Some((list, seen)) = outside.get_mut(region as usize) else { continue };
        for (_, n) in g.neighbours(h) {
            if g.regions[n] != region && near_plain(n) && seen.insert(n) {
                list.push(n);
            }
        }
    }

    outside
        .iter()
        .enumerate()
        .map(|(region, (list, seen))| {
            let mut edges = Edges::default();
            for &h in list {
                for (d, n) in g.neighbours(h) {
                    if g.regions[n] as usize != region && !seen.contains(&n) && plain(n) {
                        edges.add(n, opposite(d));
                    }
                }
            }
            edges.list
        })
        .collect()
}

/// Per restriction level with any, the hexes of up to that level and their edges to those above it.
#[must_use]
pub fn restrictions(g: &Ground) -> Vec<EdgeList> {
    let mut out = vec![EdgeList::new(); 8];
    for h in 0..g.count() {
        let own = g.cells[h].restriction();
        for (level, list) in out.iter_mut().enumerate().skip(usize::from(own)) {
            let above = |(d, n): (usize, usize)| if usize::from(g.cells[n].restriction()) > level { 1 << d } else { 0 };
            let mask = g.neighbours(h).map(above).fold(0u8, |a, b| a | b);
            if mask != 0 {
                list.push((h, mask));
            }
        }
    }
    out.retain(|l| !l.is_empty());
    out
}
