//! `hlp_data.esf`, the ways between the regions' areas as the campaign's AI plans over them.
//!
//! A node is an area one can stand on; its crossings are the places one leaves it by, each a hex of it and one of the area next to it. The
//! file's one record is a flat list:
//!
//! ```text
//! regions, then each region's number and nodes, and each node's
//!   area (its place in the region over the region's nine bits), hex, body (`Bodies`), crossings, each
//!     hex, the hex across, cost, the area across, place, land with sea?, through a port?
//!   the costs of the way from each crossing to each other one, by their places
//! 0, then tables region by region that the game fills in
//! ```

//!
//! The game makes it when the campaign's start is built, and the Assembly Kit leaves it to the start's builder too. What changes with a
//! map is made again here by the engine's rules ([`rebuild`]); what doesn't is kept, number for number. See
//! `docs/formats/campaign_map_source.md` for how near the rules come to the game's own files.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap};
use std::io::Cursor;

use rayon::prelude::*;
use rpfm_lib::files::Encodeable;
use rpfm_lib::files::esf::{BoolNode, ESF, NodeType, U32Node};

use super::super::esf;
use super::areas::AreaKind;
use super::connectivity::{Bridges, flood_order};
use super::ground::Ground;
use super::map_data::MapModel;
use super::movement_costs::{Costs, EdgeCosts, TO_BEACH_FROM_LAND, TO_BEACH_FROM_SEA, edge_costs};

pub const HLP_DATA: &str = "hlp_data.esf";
const PATHFINDER: &str = "CAI_HIGH_LEVEL_PATHFINDER";

/// An area as the files number it: its place in its region over the region's nine bits.
pub type AreaId = u16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crossing {
    pub from: (u16, u16),
    pub to: (u16, u16),
    pub cost: u32,
    pub area: AreaId,

    /// Its place among the node's, which the costs go by.
    pub place: u8,
    pub land_sea: bool,
    pub port: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub area: AreaId,
    pub at: (u16, u16),
    pub body: u32,
    pub crossings: Vec<Crossing>,

    /// Of the ways between the crossings: from each, to all the others.
    pub costs: Vec<u32>,
}

/// The nodes of every region, by its number.
#[derive(Clone, Debug)]
pub struct Ways {
    pub regions: Vec<Vec<Node>>,

    /// What follows them.
    rest: Vec<u32>,
    file: ESF,
}

impl Ways {
    /// # Errors
    ///
    /// The file isn't laid out as Attila's.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        let odd = || format!("{HLP_DATA}: not laid out as Attila's");
        let file = esf::decode(HLP_DATA, bytes)?;
        let record = esf::child(esf::root(HLP_DATA, &file)?, PATHFINDER).ok_or_else(odd)?;
        let mut values = esf::leaves(record.children().first().ok_or_else(odd)?).map(number);
        let mut next = || values.next().flatten().ok_or_else(odd);
        let mut regions = Vec::new();
        for region in 0..next()? {
            if next()? != region {
                return Err(odd());
            }
            let node = |next: &mut dyn FnMut() -> Result<u32, String>| {
                let (area, at, body) = (next()? as u16, (next()? as u16, next()? as u16), next()?);
                let crossings: Vec<Crossing> = (0..next()?)
                    .map(|_| {
                        Ok(Crossing {
                            from: (next()? as u16, next()? as u16),
                            to: (next()? as u16, next()? as u16),
                            cost: next()?,
                            area: next()? as u16,
                            place: next()? as u8,
                            land_sea: next()? != 0,
                            port: next()? != 0,
                        })
                    })
                    .collect::<Result<_, String>>()?;
                let count = crossings.len();
                let costs = (0..count * count.saturating_sub(1)).map(|_| next()).collect::<Result<_, _>>()?;
                Ok(Node { area, at, body, crossings, costs })
            };
            regions.push((0..next()?).map(|_| node(&mut next)).collect::<Result<_, String>>()?);
        }
        let rest = values.collect::<Option<_>>().ok_or_else(odd)?;
        Ok(Self { regions, rest, file })
    }

    /// # Errors
    ///
    /// The file can't be written.
    pub fn write(&self) -> Result<Vec<u8>, String> {
        let mut g = vec![long(self.regions.len() as u32)];
        for (region, nodes) in self.regions.iter().enumerate() {
            g.extend([NodeType::U16(region as u16), long(nodes.len() as u32)]);
            nodes.iter().for_each(|n| n.write(&mut g));
        }
        g.extend(self.rest.iter().copied().map(long));

        let mut file = self.file.clone();
        let mut root = file.root_node().clone();
        let NodeType::Record(top) = &mut root else { return Err(format!("{HLP_DATA}: no root")) };
        let record = top.children_mut().iter_mut().flatten().find_map(|n| match n {
            NodeType::Record(r) if r.name() == PATHFINDER => Some(r),
            _ => None,
        });
        record.ok_or_else(|| format!("{HLP_DATA}: no {PATHFINDER}"))?.set_children(vec![g]);
        file.set_root_node(root);
        let mut out = Cursor::new(Vec::new());
        file.encode(&mut out, &None).map_err(|e| format!("{HLP_DATA}: {e}"))?;
        Ok(out.into_inner())
    }
}

impl Node {
    fn write(&self, g: &mut Vec<NodeType>) {
        g.extend([NodeType::U16(self.area), NodeType::U16(self.at.0), NodeType::U16(self.at.1), long(self.body)]);
        g.push(long(self.crossings.len() as u32));
        for c in &self.crossings {
            g.extend([c.from.0, c.from.1, c.to.0, c.to.1].map(NodeType::U16));
            g.extend([long(c.cost), NodeType::U16(c.area), NodeType::U8(c.place), flag(c.land_sea), flag(c.port)]);
        }
        g.extend(self.costs.iter().copied().map(long));
    }
}

fn number(n: &NodeType) -> Option<u32> {
    if let NodeType::Bool(b) = n { Some(u32::from(*b.value())) } else { esf::u32_of(n) }
}

fn long(v: u32) -> NodeType {
    let mut n = U32Node::default();
    n.set_value(v).set_optimized(true);
    NodeType::U32(n)
}

fn flag(v: bool) -> NodeType {
    let mut n = BoolNode::default();
    n.set_value(v).set_optimized(true);
    NodeType::Bool(n)
}

const AREA_SHIFT: u32 = 9;
const REGION: u16 = (1 << AREA_SHIFT) - 1;

/// What a step over a bridge costs.
const BRIDGE_STEP: u32 = 500;

/// Two crossings between the same areas are at least this many hexes apart.
const APART: u32 = 10;

/// The town slot that is a port.
const PORT_SLOT: u8 = 1;

/// No way between two crossings of an area.
const NO_WAY: u32 = u32::MAX;

/// What armies pay for each step, as the campaign starts: the roads at their first level.
struct Steps<'a> {
    g: Ground<'a>,
    bridges: Bridges,
    costs: EdgeCosts,
    road: Option<u32>,

    /// The price of boarding and of landing away from a port.
    boarding: u32,
}

impl<'a> Steps<'a> {
    fn new(m: &MapModel<'a>, costs: &Costs, boarding: u32) -> Result<Self, String> {
        let g = Ground::new(m.hex)?;
        let bridges = Bridges::new(&g, &flood_order(&g))?;
        Ok(Self { costs: edge_costs(&g, costs)?, bridges, g, road: costs.first_road.map(u32::from), boarding })
    }

    fn town(&self, h: usize) -> bool {
        self.g.cells[h].is_sprawl() || self.g.cells[h].slot().is_some()
    }

    fn step(&self, h: usize, direction: usize, n: usize) -> Option<u32> {
        let stands = |h: usize| self.g.open(h) || self.g.bridge_cliff[h];
        if !stands(h) || !stands(n) {
            return None;
        }

        let (from, to) = (&self.g.cells[h], &self.g.cells[n]);
        if from.is_sea() != to.is_sea() {
            if from.slot() == Some(PORT_SLOT) || to.slot() == Some(PORT_SLOT) {
                return Some(0);
            }
        } else if self.town(h) || self.town(n) {
            return Some(0);
        } else if let Some(road) = self.road.filter(|_| from.roads() >> direction & 1 == 1) {
            return Some(road);
        }
        self.costs.crossed(h, direction).map(|(place, cost)| match place {
            TO_BEACH_FROM_LAND | TO_BEACH_FROM_SEA => self.boarding,
            _ => u32::from(cost),
        })
    }

    fn from(&self, h: usize) -> impl Iterator<Item = (usize, u32)> {
        let near = self.g.neighbours(h).filter_map(move |(d, n)| Some((n, self.step(h, d, n)?)));
        near.chain(self.bridges.across(h).iter().map(|&n| (n, BRIDGE_STEP)))
    }
}

/// The cheapest ways from a hex.
struct Search {
    costs: Vec<u32>,
    before: Vec<u32>,
    reached: Vec<usize>,
    open: BinaryHeap<Reverse<(u32, usize)>>,
}

impl Search {
    fn new(hexes: usize) -> Self {
        Self { costs: vec![NO_WAY; hexes], before: vec![0; hexes], reached: Vec::new(), open: BinaryHeap::new() }
    }

    /// Finds the ways from `start` until `visit`, given each hex as the cheapest way to it is found, says to stop: whether to go on
    /// from the hex, and whether to look any further.
    fn run(&mut self, steps: &Steps, start: usize, mut visit: impl FnMut(usize) -> (bool, bool)) {
        self.reached.drain(..).for_each(|h| self.costs[h] = NO_WAY);
        self.open.clear();
        self.costs[start] = 0;
        self.reached.push(start);
        self.open.push(Reverse((0, start)));
        while let Some(Reverse((cost, h))) = self.open.pop() {
            if cost > self.costs[h] {
                continue;
            }
            let (expand, further) = visit(h);
            if !further {
                return;
            }
            if !expand {
                continue;
            }
            for (n, step) in steps.from(h) {
                if cost + step < self.costs[n] {
                    if self.costs[n] == NO_WAY {
                        self.reached.push(n);
                    }
                    (self.costs[n], self.before[n]) = (cost + step, h as u32);
                    self.open.push(Reverse((cost + step, n)));
                }
            }
        }
    }

    /// The way to a hex the last run reached, from its start.
    fn way(&self, start: usize, to: usize) -> Vec<usize> {
        let mut out = vec![to];
        while let Some(&h) = out.last().filter(|&&h| h != start) {
            out.push(self.before[h] as usize);
        }
        out.reverse();
        out
    }

    /// The cost of the cheapest way between two hexes, and whether it goes through a town.
    fn between(&mut self, steps: &Steps, a: usize, b: usize) -> Option<(u32, bool)> {
        self.run(steps, a, |h| (true, h != b));
        (self.costs[b] != NO_WAY).then(|| (self.costs[b], self.way(a, b).into_iter().any(|h| steps.town(h))))
    }
}

/// Hexes by column, then row: the order the engine goes through them in.
type Hexes = BTreeSet<(u32, u32)>;

/// A crossing found: its hex of the first area, of the second.
type Found = (usize, usize);

struct Builder<'a> {
    m: &'a MapModel<'a>,
    steps: Steps<'a>,
}

/// Whether the AI's ways have a node of an area.
fn is_node(kind: AreaKind) -> bool {
    matches!(kind, AreaKind::Land | AreaKind::Bridge | AreaKind::Sea)
}

/// Where a node stands: at its region's town, else in its area's middle.
fn place(m: &MapModel, area: usize) -> usize {
    let a = &m.areas.areas[area];
    let town = m.settlements[a.region].as_ref().and_then(|s| s.slots.first()?.positions.first().copied());
    town.filter(|&h| m.areas.of_hex[h] == area).unwrap_or(a.centre)
}

fn area_id(m: &MapModel, area: usize) -> AreaId {
    let a = &m.areas.areas[area];
    (a.index << AREA_SHIFT | a.region) as AreaId
}

impl Builder<'_> {
    fn hex(&self, (c, r): (u32, u32)) -> usize {
        self.m.grid.at(c, r)
    }

    fn at(&self, h: usize) -> (u32, u32) {
        (self.m.grid.column(h), self.m.grid.row(h))
    }

    /// The other nodes' areas one reaches from an area without going through a third, and the first hexes of each.
    fn reached(&self, search: &mut Search, area: usize) -> BTreeMap<usize, Hexes> {
        let mut out = BTreeMap::<usize, Hexes>::new();
        search.run(&self.steps, place(self.m, area), |h| {
            let other = self.m.areas.of_hex[h];
            let passes = other == area || !is_node(self.m.areas.areas[other].kind);
            if !passes {
                out.entry(other).or_default().insert(self.at(h));
            }
            (passes, true)
        });
        out
    }

    /// The crossings between two areas: where the way between their middles goes over, then one more for each stretch of the border far
    /// from those there are. `near` are the hexes of the first area one comes to from the second, `far` the second's from the first.
    fn crossings(&self, search: &mut Search, (a, b): (usize, usize), near: &Hexes, far: &Hexes) -> Vec<Found> {
        let grid = self.m.grid;
        let (start, end) = (place(self.m, a), place(self.m, b));
        // Through no other town.
        let towns = [self.m.regions[start], self.m.regions[end]];
        search.run(&self.steps, start, |h| (!self.steps.town(h) || towns.contains(&self.m.regions[h]), h != end));
        let mut out = Vec::new();
        if search.costs[end] != NO_WAY {
            let way = search.way(start, end);
            let last = way.iter().rfind(|&&h| near.contains(&self.at(h)));
            let first = way.iter().find(|&&h| far.contains(&self.at(h)));
            out.extend(last.copied().zip(first.copied()));
        }

        let (mut from, mut to) = (near.clone(), far.clone());
        let part = |from: &mut Hexes, to: &mut Hexes, (f, t): Found| {
            from.retain(|&p| grid.distance(self.hex(p), f) >= APART);
            to.retain(|&p| grid.distance(self.hex(p), t) >= APART);
        };
        if let Some(&c) = out.first() {
            part(&mut from, &mut to, c);
        }
        let nearest = |list: &Hexes, h: usize| list.iter().map(|&p| self.hex(p)).min_by_key(|&p| grid.distance(p, h));
        while let Some(&start) = from.last().or_else(|| to.last()) {
            // The middle of the stretch the last hex is in.
            let mut stretch = Hexes::from([start]);
            let mut open = vec![self.hex(start)];
            while let Some(h) = open.pop() {
                for n in grid.neighbours(h).into_iter().flatten() {
                    let p = self.at(n);
                    if (from.contains(&p) || to.contains(&p)) && stretch.insert(p) {
                        open.push(n);
                    }
                }
            }
            let count = stretch.len() as u32;
            let middle = grid.at(stretch.iter().map(|p| p.0).sum::<u32>() / count, stretch.iter().map(|p| p.1).sum::<u32>() / count);

            // Not where the two sides' nearest hexes left are much farther apart than the border is wide.
            let found = nearest(&from, middle).zip(nearest(&to, middle)).filter(|&(f, t)| {
                let apart = grid.distance(f, t);
                let wide = |list: &Hexes, h: usize| nearest(list, h).is_some_and(|n| apart < 2 * grid.distance(n, h));
                wide(far, f) && wide(near, t)
            });
            if let Some(c) = found {
                out.push(c);
                part(&mut from, &mut to, c);
            } else {
                from.remove(&start);
                to.remove(&start);
            }
        }
        out
    }

    /// The crossing of an area's side.
    fn crossing(&self, search: &mut Search, (a, b): (usize, usize), (from, to): Found) -> Crossing {
        let there = search.between(&self.steps, from, to);
        let back = search.between(&self.steps, to, from);
        let of = |h: usize| (self.m.grid.column(h) as u16, self.m.grid.row(h) as u16);
        let land_sea = self.m.areas.areas[a].kind != self.m.areas.areas[b].kind;
        Crossing {
            from: of(from),
            to: of(to),
            cost: there.map_or(0, |w| w.0),
            area: area_id(self.m, b),
            place: 0,
            land_sea,
            port: land_sea && there.into_iter().chain(back).any(|w| w.1),
        }
    }

    /// The costs of the ways between a node's crossings, inside its area; `kept` those known already, by the crossings' numbers.
    fn between(&self, search: &mut Search, area: usize, crossings: &[Crossing], kept: impl Fn(usize, usize) -> Option<u32>) -> Vec<u32> {
        let hex = |p: (u16, u16)| self.hex((p.0.into(), p.1.into()));
        let mut out = Vec::with_capacity(crossings.len() * crossings.len().saturating_sub(1));
        for (i, c) in crossings.iter().enumerate() {
            let others = || (0..crossings.len()).filter(|&j| j != i);
            if others().any(|j| kept(i, j).is_none()) {
                let start = hex(c.from);
                search.run(&self.steps, start, |h| (h == start || self.inside(area, h), true));
            }
            out.extend(others().map(|j| kept(i, j).unwrap_or_else(|| search.costs[hex(crossings[j].from)])));
        }
        out
    }

    fn inside(&self, area: usize, h: usize) -> bool {
        self.m.areas.of_hex[h] == area && !self.steps.town(h)
    }
}

/// The price of boarding away from a port that a file was made with: most of its crossings from land to sea have it.
fn boarding(ways: &Ways) -> u32 {
    let mut counts = HashMap::<u32, usize>::new();
    let all = ways.regions.iter().flatten().flat_map(|n| &n.crossings);
    all.filter(|c| c.land_sea && !c.port).for_each(|c| *counts.entry(c.cost).or_default() += 1);
    counts.into_iter().max_by_key(|&(cost, n)| (n, cost)).map_or(0, |c| c.0)
}

/// The areas of a map that are as they were in another: the other's number of each.
fn unchanged(before: &MapModel, after: &MapModel) -> Vec<Option<usize>> {
    let names = |m: &MapModel| m.hex.regions().cloned().collect::<Vec<_>>();
    let (old, new) = (names(before), names(after));
    let mut was: Vec<Option<usize>> = vec![None; after.areas.areas.len()];
    let mut same = vec![before.areas.of_hex.len() == after.areas.of_hex.len(); was.len()];
    for (&a, &b) in after.areas.of_hex.iter().zip(&before.areas.of_hex) {
        same[a] &= *was[a].get_or_insert(b) == b;
    }
    for (a, was) in was.iter_mut().enumerate() {
        let area = &after.areas.areas[a];
        *was = was.filter(|&b| {
            let b = &before.areas.areas[b];
            same[a] && b.hexes == area.hexes && b.kind == area.kind && old[b.region] == new[area.region]
        });
    }
    was
}

/// The AI's ways of a changed map: `game` are the map's before, `before`, and what lies between areas that are as they were stays so.
///
/// # Errors
///
/// `game` can't be read, or the map can't be built from as it is.
pub fn rebuild(game: &[u8], before: &MapModel, after: &MapModel, costs: &Costs) -> Result<Vec<u8>, String> {
    let ways = Ways::read(game)?;
    let was = unchanged(before, after);
    ways.with(Some((before, &was)), after, costs)?.write()
}

impl Ways {
    /// Every node of a map made anew.
    ///
    /// # Errors
    ///
    /// The map can't be built from as it is.
    pub fn made_anew(&self, m: &MapModel, costs: &Costs) -> Result<Self, String> {
        self.with(None, m, costs)
    }

    fn with(&self, before: Option<(&MapModel, &[Option<usize>])>, m: &MapModel, costs: &Costs) -> Result<Self, String> {
        let b = Builder { steps: Steps::new(m, costs, boarding(self))?, m };
        let node_of: HashMap<AreaId, &Node> = self.regions.iter().flatten().map(|n| (n.area, n)).collect();
        let nodes: Vec<usize> = m.areas.of_region.iter().flatten().copied().filter(|&a| is_node(m.areas.areas[a].kind)).collect();

        // The node each area had, if it is as it was, and the areas now of the nodes there were.
        let old: HashMap<usize, (usize, &Node)> = before
            .iter()
            .flat_map(|(before, was)| nodes.iter().filter_map(|&a| Some((a, (was[a]?, *node_of.get(&area_id(before, was[a]?))?)))))
            .collect();
        let now: HashMap<AreaId, usize> = old.iter().map(|(&a, (_, n))| (n.area, a)).collect();

        let new_search = || Search::new(m.areas.of_hex.len());
        let reached_from = |areas: Vec<usize>| -> HashMap<usize, BTreeMap<usize, Hexes>> {
            areas.into_par_iter().map_init(new_search, |s, a| (a, b.reached(s, a))).collect()
        };
        let mut reached = reached_from(nodes.iter().copied().filter(|a| !old.contains_key(a)).collect());
        let beside: BTreeSet<usize> = reached.values().flat_map(BTreeMap::keys).copied().filter(|a| old.contains_key(a)).collect();
        reached.extend(reached_from(beside.into_iter().collect()));

        // Both ways round, a pair once, the first the earlier region's.
        let number: HashMap<usize, usize> = nodes.iter().enumerate().map(|(i, &a)| (a, i)).collect();
        let mut pairs: Vec<(usize, usize)> = reached
            .iter()
            .flat_map(|(&a, to)| to.keys().map(move |&other| (a, other)))
            .filter(|&(a, other)| number[&a] < number[&other] && !(old.contains_key(&a) && old.contains_key(&other)))
            .filter(|(a, other)| reached.get(other).is_some_and(|r| r.contains_key(a)))
            .collect();
        pairs.sort_unstable_by_key(|(a, other)| (number[a], number[other]));
        let made: Vec<Vec<(usize, Crossing)>> = pairs
            .into_par_iter()
            .map_init(new_search, |s, (a, other)| {
                let found = b.crossings(s, (a, other), &reached[&other][&a], &reached[&a][&other]);
                let sides = found.into_iter().flat_map(|(f, t)| [(a, other, f, t), (other, a, t, f)]);
                sides.map(|(a, other, f, t)| (a, b.crossing(s, (a, other), (f, t)))).collect()
            })
            .collect();
        let mut fresh = HashMap::<usize, Vec<Crossing>>::new();
        made.into_iter().flatten().for_each(|(a, c)| fresh.entry(a).or_default().push(c));

        let node = |s: &mut Search, &a: &usize| {
            let was = old.get(&a);
            // Those left of the node's, with the places they had.
            let kept = was.iter().flat_map(|(_, n)| &n.crossings).filter_map(|c| {
                let area = area_id(m, *now.get(&c.area)?);
                Some((usize::from(c.place), Crossing { area, ..*c }))
            });
            let (mut places, mut crossings): (Vec<usize>, Vec<Crossing>) = kept.unzip();
            let whole = was.is_some_and(|(_, n)| n.crossings.len() == crossings.len()) && !fresh.contains_key(&a);
            let costs = if let Some((_, n)) = was.filter(|_| whole) {
                n.costs.clone()
            } else {
                // The places run on without gaps, and the costs go by them.
                let mut order: Vec<usize> = (0..crossings.len()).collect();
                order.sort_unstable_by_key(|&i| places[i]);
                crossings = order.iter().map(|&i| crossings[i]).collect();
                places = order.iter().map(|&i| places[i]).collect();
                crossings.extend(fresh.get(&a).into_iter().flatten());
                crossings.iter_mut().enumerate().for_each(|(i, c)| c.place = i as u8);
                b.between(s, a, &crossings, |i, j| {
                    let (_, n) = was?;
                    let (from, to) = (*places.get(i)?, *places.get(j)?);
                    n.costs.get(from * (n.crossings.len() - 1) + to - usize::from(from < to)).copied()
                })
            };

            // It stands where it stood unless what it stands at has moved.
            let stands = place(m, a);
            let stood = was.zip(before).filter(|((area, _), (before, _))| place(before, *area) == stands);
            let at = stood.map_or((m.grid.column(stands) as u16, m.grid.row(stands) as u16), |((_, n), _)| n.at);
            Node { area: area_id(m, a), at, body: m.areas.areas[a].group as u32, crossings, costs }
        };
        let made: Vec<Node> = nodes.par_iter().map_init(new_search, node).collect();
        if let Some(n) = made.iter().find(|n| n.crossings.len() > usize::from(u8::MAX)) {
            let name = m.hex.regions().nth(usize::from(n.area & REGION)).map_or("", String::as_str);
            return Err(format!("{name} has more ways out than {HLP_DATA} holds, {}", u8::MAX));
        }
        let mut regions = vec![Vec::new(); m.areas.of_region.len()];
        made.into_iter().for_each(|n| regions[usize::from(n.area & REGION)].push(n));
        Ok(Self { regions, rest: self.rest.clone(), file: self.file.clone() })
    }
}

#[cfg(test)]
mod tests {
    use rpfm_lib::files::esf::{ESFSignature, RecordNode, RecordNodeFlags};

    use super::super::grid::Grid;
    use super::super::map_data::Earlier;
    use super::super::map_hex::{Cell, MapHex, Terrain};
    use super::*;

    /// 40 by 40 of three regions: `a` in the south, `b` and `c` over it, west and east.
    fn map() -> MapHex {
        let mut m = MapHex { width: 40, height: 40, land_regions: ["a", "b", "c"].map(String::from).to_vec(), ..MapHex::default() };
        m.land_grounds = vec!["grass".into()];
        m.cells = vec![Cell::default(); 1600];
        for (h, c) in m.cells.iter_mut().enumerate() {
            c.set_region(Some(if h / 40 < 20 { 0 } else { 1 + u32::from(h % 40 >= 20) }));
            c.set_terrain(Terrain::Land);
            c.set_passable(true);
            c.set_ground(Some(0));
        }
        m
    }

    fn empty() -> Ways {
        let record = |name: &str, group| {
            let mut r = RecordNode::default();
            r.set_record_flags(RecordNodeFlags::IS_RECORD_NODE);
            r.set_name(name.to_owned());
            r.set_children(vec![group]);
            NodeType::Record(Box::new(r))
        };
        let mut file = ESF::default();
        file.set_signature(ESFSignature::CAAB);
        file.set_root_node(record("CAI_HLP_ROOT", vec![record(PATHFINDER, vec![long(0)])]));
        Ways { regions: Vec::new(), rest: vec![0, 7], file }
    }

    /// Every crossing with the one back, by the hexes of both.
    fn is_two_way(w: &Ways) -> bool {
        let all: Vec<(AreaId, &Crossing)> = w.regions.iter().flatten().flat_map(|n| n.crossings.iter().map(|c| (n.area, c))).collect();
        all.iter().all(|(a, c)| all.iter().any(|(b, d)| (c.area, c.from, c.to) == (*b, d.to, d.from) && d.area == *a))
    }

    #[test]
    fn a_changed_border_changes_only_the_ways_over_it() {
        let grounds = [("grass", 100), ("river", 150)].map(|(g, c)| (g.to_owned(), c)).into();
        let costs = Costs { grounds, ..Costs::default() };
        let model = |m| MapModel::new(m, 400.0, &Earlier::default()).unwrap();
        let first = map();
        let before = model(&first);
        let ways = empty().made_anew(&before, &costs).unwrap();
        assert_eq!(ways.regions.iter().map(Vec::len).collect::<Vec<_>>(), [1, 1, 1]);
        assert!(is_two_way(&ways) && ways.regions.iter().flatten().all(|n| n.crossings.len() >= 2));
        let node = &ways.regions[0][0];
        assert_eq!(node.costs.len(), node.crossings.len() * (node.crossings.len() - 1));
        assert!(node.crossings.iter().all(|c| c.cost == 100) && node.costs.iter().all(|&c| c != NO_WAY));

        let file = ways.write().unwrap();
        assert_eq!(rebuild(&file, &before, &before, &costs).unwrap(), file);

        // `c` takes a piece of `b`: what lies between `a` and `a`'s other neighbours follows, and nothing is left one-way.
        let mut second = first.clone();
        let g = Grid { width: 40, height: 40 };
        (0..1600).filter(|&h| g.distance(h, g.at(19, 32)) < 5).for_each(|h| second.cells[h].set_region(Some(2)));
        let after = Ways::read(&rebuild(&file, &before, &model(&second), &costs).unwrap()).unwrap();
        assert!(is_two_way(&after));
        assert_eq!((after.regions[0][0].at, &after.rest), (node.at, &ways.rest));
        assert_ne!(after.regions[1], ways.regions[1]);
    }
}
