//! The campaign map's roads as the game levels them: every way over the painted roads from a settlement to another, cut into segments by
//! the pairs of settlements that share each stretch.
//!
//! Ported from CAIME's `Roads` classes (see THIRD_PARTY.md).

use std::collections::{BTreeSet, HashMap};

use super::super::pathfinding::Road;
use super::ground::{Ground, opposite};
use super::map_hex::MAIN_SLOT;

/// A step over a hex's edge: the hex times six, and the direction.
type HalfEdge = usize;

/// A way from a settlement to another (or a dead end within its own sprawl, back to itself), by its regions.
struct Way {
    pair: (u32, u32),
    steps: Vec<HalfEdge>,
}

struct Step {
    from: usize,
    direction: usize,
    to: usize,

    /// The region of the sprawl it enters.
    sprawl: Option<u32>,

    /// The edges still to go on by.
    left: u8,
}

struct Walker<'a> {
    g: &'a Ground<'a>,
    chain: Vec<Step>,

    /// How many of the chain's steps leave each hex.
    on_chain: Vec<u16>,
    origin: u32,
    ways: Vec<Way>,
}

impl Walker<'_> {
    fn walk(&mut self, town: usize, direction: usize) {
        self.origin = self.g.regions[town];
        self.enter(town, direction, Some(self.origin));
        while let Some(step) = self.chain.last_mut() {
            if step.left == 0 {
                self.on_chain[step.from] -= 1;
                self.chain.pop();
                continue;
            }

            let next = step.left.trailing_zeros() as usize;
            step.left &= step.left - 1;
            let (to, sprawl) = (step.to, step.sprawl);
            self.enter(to, next, sprawl);
        }
    }

    /// Goes a step on, and decides whether the way ends there.
    fn enter(&mut self, from: usize, direction: usize, from_sprawl: Option<u32>) {
        let Some((_, to)) = self.g.neighbours(from).find(|n| n.0 == direction) else { return };
        let cell = &self.g.cells[to];
        let sprawl = cell.is_sprawl().then_some(self.g.regions[to]);
        self.chain.push(Step { from, direction, to, sprawl, left: 0 });
        self.on_chain[from] += 1;

        // In another settlement's sprawl a way only goes on within it: the roads inside would join towns no road does.
        if from_sprawl.is_some_and(|s| s != self.origin) && sprawl != from_sprawl {
            return;
        }
        if cell.slot() == Some(MAIN_SLOT) {
            self.found(self.g.regions[to]);
            return;
        }

        let on = cell.roads() & !(1 << opposite(direction));
        if on == 0 {
            self.found(self.origin);
        } else if self.on_chain[to] == 0
            && let Some(step) = self.chain.last_mut()
        {
            step.left = on;
        }
    }

    fn found(&mut self, region: u32) {
        let pair = (self.origin.min(region), self.origin.max(region));
        if pair.0 == pair.1 && !self.chain.iter().all(|s| self.g.cells[s.from].is_sprawl()) {
            return;
        }
        self.ways.push(Way { pair, steps: self.chain.iter().map(|s| s.from * 6 + s.direction).collect() });
    }
}

/// The road segments, in the file's order.
#[must_use]
pub fn road_segments(g: &Ground) -> Vec<Road> {
    let mut w = Walker { g, chain: Vec::new(), on_chain: vec![0; g.count()], origin: 0, ways: Vec::new() };
    for h in 0..g.count() {
        let c = &g.cells[h];
        if c.slot() == Some(MAIN_SLOT) {
            (0..6).filter(|d| c.roads() >> d & 1 == 1).for_each(|d| w.walk(h, d));
        }
    }

    // By their pairs, and the last found first within one: the order the segments come out in.
    let mut ways = w.ways;
    ways.reverse();
    ways.sort_by_key(|w| w.pair);

    // The set of pairs over each step, the sets numbered as they appear; 0 the empty one.
    let mut sets: Vec<BTreeSet<(u32, u32)>> = vec![BTreeSet::new()];
    let mut numbers: HashMap<BTreeSet<(u32, u32)>, u32> = HashMap::from([(BTreeSet::new(), 0)]);
    let mut unions: HashMap<(u32, (u32, u32)), u32> = HashMap::new();
    let mut set_of = vec![0u32; g.count() * 6];
    for way in &ways {
        for &s in &way.steps {
            let set = set_of[s];
            set_of[s] = *unions.entry((set, way.pair)).or_insert_with(|| {
                let mut with = sets[set as usize].clone();
                with.insert(way.pair);
                *numbers.entry(with.clone()).or_insert_with(|| {
                    sets.push(with);
                    sets.len() as u32 - 1
                })
            });
        }
    }

    let mut hexes: Vec<(Vec<(usize, u8)>, HashMap<usize, usize>)> = vec![Default::default(); sets.len()];
    for (s, &set) in set_of.iter().enumerate().filter(|(_, set)| **set != 0) {
        let (h, d) = (s / 6, s % 6);
        let Some((_, n)) = g.neighbours(h).find(|n| n.0 == d) else { continue };
        let (list, at) = &mut hexes[set as usize];
        for (h, d) in [(h, d), (n, opposite(d))] {
            let i = *at.entry(h).or_insert_with(|| {
                list.push((h, 0));
                list.len() - 1
            });
            list[i].1 |= 1 << d;
        }
    }
    let place = |&(h, mask): &(usize, u8)| (g.grid.column(h) as u16, g.grid.row(h) as u16, mask);
    sets.iter()
        .zip(&hexes)
        .filter(|(_, (list, _))| !list.is_empty())
        .map(|(pairs, (list, _))| Road {
            // The file counts the regions from 1.
            pairs: pairs.iter().map(|&(a, b)| (a as u16 + 1, b as u16 + 1)).collect(),
            edges: list.iter().map(place).collect(),
        })
        .collect()
}
