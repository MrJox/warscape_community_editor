//! Which regions trade with which over a campaign map's painted trade routes, and by what hexes: by land between regions with a common
//! border (a bridge joins two), by sea between the ports of one body of water.
//!
//! Ported from CAIME's `ConnectivityScanner`, `RoutePlanner` and `PathSearcher` (see THIRD_PARTY.md).

use rayon::prelude::*;

use super::ground::{Ground, NONE};
use super::map_hex::{MAIN_SLOT, PORT_SLOT};

/// A route's medium.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Medium {
    Land,
    Sea,
}

/// A pair of regions that may trade, and the hexes between their towns, none when the painted routes don't join them.
#[derive(Clone, Debug)]
pub struct Route {
    pub from: u32,
    pub to: u32,
    pub path: Option<Vec<usize>>,
}

/// Whether two neighbours' painted edges can meet: any of one's with any opposite of the other's.
#[must_use]
pub fn edges_meet(g: &Ground, a: usize, b: usize) -> bool {
    let other = g.cells[b].trade_routes();
    ((other & 7) << 3 | other >> 3) & g.cells[a].trade_routes() != 0
}

/// Inland: land that is not coast.
#[must_use]
pub fn inland(g: &Ground, h: usize) -> bool {
    !g.cells[h].is_sea() && !g.coast(h)
}

/// What the map says of the regions' trade.
struct Links {
    /// Whether each region has a settlement.
    settled: Vec<bool>,

    /// The hexes each region's routes start at, beside its town and its port.
    starts: Vec<Vec<usize>>,

    /// The regions beyond each region's land borders, those of a higher number alone.
    borders: Vec<Vec<u32>>,

    /// The regions with a port on each body of water.
    waters: Vec<Vec<u32>>,
}

struct Scanner<'a> {
    g: &'a Ground<'a>,
    links: Links,
    water_of: Vec<u32>,

    /// The hexes around the last one looked at, by the ports' walk and by the water's flood alike: a flood within the walk leaves its
    /// own there, and the walk goes on with them. The game's files have the routes that come of it.
    around: [u32; 6],
}

impl Links {
    fn new(g: &Ground) -> Self {
        let count = g.hex.region_count();
        let mut settled = vec![false; count];
        for (c, &r) in g.cells.iter().zip(&g.regions) {
            settled[r as usize] |= c.slot() == Some(MAIN_SLOT);
        }

        let links = Self { settled, starts: vec![Vec::new(); count], borders: vec![Vec::new(); count], waters: Vec::new() };
        let mut s = Scanner { g, links, water_of: vec![NONE; g.count()], around: [NONE; 6] };
        let mut crossed = vec![false; g.count()];
        for h in 0..g.count() {
            s.starts(h);
            s.region_links(h);
            if g.cells[h].is_bridge() && !crossed[h] {
                s.bridge(h, &mut crossed);
            }
        }

        let mut links = s.links;
        for list in links.borders.iter_mut().chain(&mut links.waters) {
            list.sort_unstable();
            list.dedup();
        }
        links
    }
}

impl Scanner<'_> {
    fn starts(&mut self, h: usize) {
        let g = self.g;
        let c = &g.cells[h];
        let owner = match c.slot() {
            _ if c.trade_routes() == 0 => return,
            Some(MAIN_SLOT) if inland(g, h) => Some(g.regions[h]),

            // A port's sea hex belongs to the region of the port's land.
            Some(PORT_SLOT) if c.is_sea() => {
                g.neighbours(h).filter(|n| g.cells[n.1].slot() == Some(PORT_SLOT) && !g.cells[n.1].is_sea()).last().map(|n| g.regions[n.1])
            }
            _ => return,
        };
        let Some(owner) = owner else { return };
        for (_, n) in g.neighbours(h) {
            let list = &mut self.links.starts[owner as usize];
            if g.cells[n].slot() != c.slot() && edges_meet(g, h, n) && !list.contains(&n) {
                list.push(n);
            }
        }
    }

    fn region_links(&mut self, h: usize) {
        let g = self.g;
        let (c, region) = (&g.cells[h], g.regions[h]);
        if inland(g, h) && self.links.settled[region as usize] {
            for (_, n) in g.neighbours(h).filter(|_| c.is_passable()) {
                let other = g.regions[n];
                if g.passable_land(n) && other != region && self.links.settled[other as usize] {
                    self.border(region, other);
                }
            }
        } else if c.is_sea() {
            if self.water_of[h] == NONE {
                self.flood(h);
            }
        } else if c.slot() == Some(PORT_SLOT) {
            self.around = g.around[h];
            for d in 0..6 {
                let n = self.around[d] as usize;
                if !g.cells.get(n).is_some_and(|c| c.is_sea()) {
                    continue;
                }
                if self.water_of[n] == NONE {
                    self.flood(n);
                }
                self.links.waters[self.water_of[n] as usize].push(region);
            }
        }
    }

    /// A new body of water; its hexes are taken last in, first out, which the ports' walk sees.
    fn flood(&mut self, seed: usize) {
        let water = self.links.waters.len() as u32;
        self.links.waters.push(Vec::new());
        let mut open = vec![seed];
        while let Some(h) = open.pop() {
            self.water_of[h] = water;
            self.around = self.g.around[h];
            for n in self.around.map(|n| n as usize) {
                if self.g.cells.get(n).is_some_and(|c| c.is_sea()) && self.water_of[n] == NONE {
                    open.push(n);
                }
            }
        }
    }

    /// The regions at a bridge's ends border each other.
    fn bridge(&mut self, seed: usize, crossed: &mut [bool]) {
        crossed[seed] = true;
        let (mut span, mut regions) = (vec![seed], Vec::new());
        let mut next = 0;
        while let Some(&h) = span.get(next) {
            next += 1;
            for (_, n) in self.g.neighbours(h) {
                if self.g.cells[n].is_bridge() && !std::mem::replace(&mut crossed[n], true) {
                    span.push(n);
                }
                if !self.g.cells[n].is_sea() && !regions.contains(&self.g.regions[n]) {
                    regions.push(self.g.regions[n]);
                }
            }
        }
        for (i, &a) in regions.iter().enumerate() {
            regions[i + 1..].iter().for_each(|&b| self.border(a, b));
        }
    }

    fn border(&mut self, a: u32, b: u32) {
        self.links.borders[a.min(b) as usize].push(a.max(b));
    }
}

/// The land and the sea routes, in the file's order: those with a path, then those without.
#[must_use]
pub fn routes(g: &Ground) -> [Vec<Route>; 2] {
    let links = Links::new(g);
    let by_land = links.borders.iter().enumerate().filter(|(_, to)| !to.is_empty());
    let land: Vec<(u32, &[u32])> = by_land.map(|(from, to)| (from as u32, to.as_slice())).collect();
    let sea: Vec<(u32, &[u32])> = links.waters.iter().flat_map(|w| (1..w.len()).map(|i| (w[i - 1], &w[i..]))).collect();
    [(Medium::Land, land), (Medium::Sea, sea)].map(|(medium, sources)| {
        let found: Vec<Vec<Route>> = sources
            .par_iter()
            .map_init(
                || Search { g, seen: vec![0; g.count()], run: 0, nodes: Vec::new() },
                |search, &(from, to)| {
                    let mut out: Vec<Route> = to.iter().map(|&to| Route { from, to, path: None }).collect();
                    let starts = &links.starts[from as usize];
                    starts.iter().filter(|&&h| medium.holds(g, h)).for_each(|&h| search.run(medium, h, &links.starts, &mut out));
                    out
                },
            )
            .collect();
        let (mut joined, apart): (Vec<Route>, Vec<Route>) = found.into_iter().flatten().partition(|r| r.path.is_some());
        joined.extend(apart);
        joined
    })
}

impl Medium {
    fn holds(self, g: &Ground, h: usize) -> bool {
        match self {
            Self::Land => inland(g, h),
            Self::Sea => g.cells[h].is_sea(),
        }
    }

    /// Whether a path ends at a hex: a town (a port by sea), or out of the medium. A bridge is the water a land route goes over.
    pub(super) fn ends(self, g: &Ground, h: usize) -> bool {
        let c = &g.cells[h];
        match self {
            Self::Land => c.slot() == Some(MAIN_SLOT) || c.is_sea() && !c.is_bridge(),
            Self::Sea => c.slot() == Some(PORT_SLOT) || inland(g, h),
        }
    }
}

/// A hex of a path, the one before it, and the length up to it.
struct Node {
    hex: usize,
    before: Option<usize>,
    length: usize,
}

struct Search<'a> {
    g: &'a Ground<'a>,

    /// The run each hex was last seen in.
    seen: Vec<u32>,
    run: u32,
    nodes: Vec<Node>,
}

impl Search<'_> {
    /// Follows the painted routes from a hex, all the paths a hex longer each turn, and gives each route the first to reach it, when it is
    /// shorter than the one it has.
    fn run(&mut self, medium: Medium, start: usize, starts: &[Vec<usize>], routes: &mut [Route]) {
        self.run += 1;
        self.nodes.clear();
        self.nodes.push(Node { hex: start, before: None, length: 1 });
        let mut paths = vec![0];
        while !paths.is_empty() {
            let mut kept = Vec::with_capacity(paths.len());
            let mut forked = Vec::new();
            for node in paths {
                let h = self.nodes[node].hex;
                self.seen[h] = self.run;
                if !medium.ends(self.g, h) && self.offer(node, starts, routes) {
                    kept.extend(self.extend(node, &mut forked));
                }
            }
            kept.append(&mut forked);
            paths = kept;
        }
    }

    /// Whether a path may still serve some route when it is longer.
    fn offer(&self, node: usize, starts: &[Vec<usize>], routes: &mut [Route]) -> bool {
        let Node { hex, length, .. } = self.nodes[node];
        let mut useful = false;
        for r in routes.iter_mut().filter(|r| r.path.as_ref().is_none_or(|p| p.len() > length)) {
            if starts[r.to as usize].contains(&hex) {
                let mut path: Vec<usize> =
                    std::iter::successors(Some(node), |&n| self.nodes[n].before).map(|n| self.nodes[n].hex).collect();
                path.reverse();
                r.path = Some(path);
                return false;
            }
            useful = true;
        }
        useful
    }

    /// Takes a path on by its hex's first edge to a hex not seen, and forks it at each of the edges after that one.
    fn extend(&mut self, node: usize, forked: &mut Vec<usize>) -> Option<usize> {
        let Node { hex, length, .. } = self.nodes[node];
        let mask = self.g.cells[hex].trade_routes();
        let mut on = (0..6).filter(|d| mask >> d & 1 == 1).map(|d| self.g.around[hex][d]).filter(|&n| n != NONE).map(|n| n as usize);
        let next = on.by_ref().find(|&n| self.seen[n] != self.run)?;
        let mut add = |hex: usize| {
            self.nodes.push(Node { hex, before: Some(node), length: length + 1 });
            self.nodes.len() - 1
        };
        let extended = add(next);
        let others: Vec<usize> = on.collect();
        for n in others {
            let on_path = std::iter::successors(Some(extended), |&i| self.nodes[i].before).any(|i| self.nodes[i].hex == n);
            if !on_path {
                self.nodes.push(Node { hex: n, before: Some(node), length: length + 1 });
                forked.push(self.nodes.len() - 1);
            }
        }
        Some(extended)
    }
}
