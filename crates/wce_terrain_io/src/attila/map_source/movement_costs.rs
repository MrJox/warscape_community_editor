//! What a step costs on the campaign map: the exact costs of each hex's edges, and the least it may cost from one tile group to every
//! other, which the pathfinder plans with.
//!
//! Ported from CAIME's `MovementCostsGenerator` and its `Heuristic` classes (see THIRD_PARTY.md).

use std::collections::HashMap;

use rayon::prelude::*;

use super::connectivity::{Bridges, TileGroups};
use super::ground::{Ground, Kind, NONE};
use super::map_hex::Terrain;

/// The db's costs.
#[derive(Clone, Debug, Default)]
pub struct Costs {
    /// `campaign_ground_types`: each type's `movement_cost`, `river` too.
    pub grounds: HashMap<String, u16>,

    /// The `movement_cost` of the campaign's best road (`campaign_map_roads`).
    pub best_road: Option<u16>,

    /// That of its first level, which the campaign starts with.
    pub first_road: Option<u16>,
}

impl Costs {
    /// By a map's ground type numbers, the rivers' last.
    fn by_ground(&self, g: &Ground) -> Result<Vec<u16>, String> {
        let cost = |name: &str| {
            let missing = || format!("the ground type {name} has no row in campaign_ground_types");
            self.grounds.get(name).copied().ok_or_else(missing)
        };
        g.hex.grounds().map(String::as_str).chain(["river"]).map(cost).collect()
    }
}

/// The first costs of the table: none, then the two the game fills in, for boarding and landing.
const FREE: u8 = 0;
pub(super) const TO_BEACH_FROM_LAND: u8 = 1;
pub(super) const TO_BEACH_FROM_SEA: u8 = 2;

/// An edge byte's top bit: whether one can cross; the rest is the cost's place in the table.
const CROSSED: u8 = 0x80;

/// The costs' table, and six edge bytes a hex.
pub struct EdgeCosts {
    pub table: Vec<u16>,
    pub edges: Vec<[u8; 6]>,
}

impl EdgeCosts {
    /// The cost of a hex's edge and its place in the table, if one can cross it.
    pub(super) fn crossed(&self, h: usize, direction: usize) -> Option<(u8, u16)> {
        let edge = self.edges[h][direction];
        let place = edge & !CROSSED;
        (edge & CROSSED != 0).then(|| (place, self.table[usize::from(place)]))
    }
}

/// # Errors
///
/// A ground type without a cost, a hex without a ground type, or more different costs than the file holds.
pub fn edge_costs(g: &Ground, costs: &Costs) -> Result<EdgeCosts, String> {
    let by_ground = costs.by_ground(g)?;
    let river = *by_ground.last().unwrap_or(&0);
    let grounds = by_ground.len() - 1;
    let cost_of = |h: usize| {
        let ground = g.cells[h].ground().map(usize::from).filter(|&i| i < grounds);
        ground
            .map(|i| by_ground[i])
            .ok_or_else(|| format!("the hex at {}, {} has no ground type: every passable hex needs one", g.grid.column(h), g.grid.row(h)))
    };

    let mut table = vec![0u16; 3];
    let mut index = HashMap::from([(0u16, 0usize)]);
    let mut place = |cost: u16| {
        let i = *index.entry(cost).or_insert_with(|| {
            table.push(cost);
            table.len() - 1
        });
        u8::try_from(i).ok().filter(|&i| i < CROSSED).ok_or_else(|| "the map's edges have more than 127 different costs".to_owned())
    };

    let beach = |h: usize| g.cells[h].terrain() == Terrain::Beach;
    let river_at = |h: usize| g.cells[h].rivers() != 0;
    let mut edges = vec![[0u8; 6]; g.count()];
    for (h, out) in edges.iter_mut().enumerate() {
        for (d, n) in g.neighbours(h) {
            let cost = if !g.cells[h].is_passable() {
                FREE
            } else if !g.cells[n].is_passable() {
                place(cost_of(h)?)?
            } else {
                let to = g.kind(n);
                let sea = g.cells[h].is_sea();
                match () {
                    () if g.cliff(h) || g.cliff(n) => None,
                    () if river_at(h) => (to == Kind::Land).then_some(FREE),
                    () if beach(h) => matches!(to, Kind::Land | Kind::Sea).then_some(FREE),
                    () if !sea && beach(n) => Some(TO_BEACH_FROM_LAND),
                    () if !sea && river_at(n) => Some(place(river)?),
                    () if sea && beach(n) && !river_at(n) => Some(TO_BEACH_FROM_SEA),
                    () => None,
                }
                .map_or_else(|| place(((u32::from(cost_of(h)?) + u32::from(cost_of(n)?)) / 2) as u16), Ok)?
            };
            out[d] = cost | if crosses(g, h, n) { CROSSED } else { 0 };
        }
    }
    Ok(EdgeCosts { table, edges })
}

/// Whether a unit steps from a hex to the next.
fn crosses(g: &Ground, h: usize, n: usize) -> bool {
    let stands = |h: usize| g.cells[h].is_passable() && (!g.cliff(h) || g.bridge_cliff[h]);
    if !stands(h) || !stands(n) {
        return false;
    }

    let beach = |h: usize| g.cells[h].terrain() == Terrain::Beach;
    let river = |h: usize| g.cells[h].rivers() != 0;
    let to = g.kind(n);
    if river(h) {
        to == Kind::Land
    } else if beach(h) {
        matches!(to, Kind::Land | Kind::Sea)
    } else if g.bridge_cliff[h] {
        to == Kind::Land
    } else if g.cells[h].is_sea() {
        beach(n) && !river(n) || to == Kind::Sea
    } else {
        beach(n) || river(n) || !g.cells[n].is_sea()
    }
}

/// The least a step may cost: open ground, a river, the best road without a table of them; over a bridge; and no step at all.
const OPEN_STEP: u16 = 325;
const RIVER_STEP: u16 = 65;
const ROAD_STEP: u16 = 50;
const BRIDGE_STEP: u32 = 500;
const NO_STEP: u16 = u16::MAX;

/// A tile group that is not reached from another.
const UNREACHED: u32 = 0x7FFF_FFFF;

/// The distances of every tile group to every other, row by row.
///
/// # Errors
///
/// A ground type without a cost.
pub fn distances(g: &Ground, costs: &Costs, bridges: &Bridges, groups: &TileGroups, rims: &[Vec<usize>]) -> Result<Vec<u32>, String> {
    let by_ground = costs.by_ground(g)?;
    let cost_of = |h: usize| g.cells[h].ground().and_then(|i| by_ground.get(usize::from(i))).copied().unwrap_or(0);
    let road = costs.best_road.unwrap_or(ROAD_STEP);
    let stands = |h: usize| g.cells[h].is_passable() && (!g.cliff(h) || g.bridge_cliff[h]);
    let steps: Vec<[u16; 6]> = (0..g.count())
        .into_par_iter()
        .map(|h| {
            let mut out = [NO_STEP; 6];
            for (d, n) in g.neighbours(h).filter(|n| stands(h) && stands(n.1)) {
                let c = &g.cells[n];
                out[d] = if c.is_sprawl() {
                    0
                } else if c.roads() != 0 {
                    road
                } else if c.rivers() != 0 {
                    (u32::from(cost_of(h)) + u32::from(cost_of(n))).div_ceil(2).max(u32::from(RIVER_STEP)) as u16
                } else {
                    OPEN_STEP
                };
            }
            out
        })
        .collect();
    let across: Vec<&[usize]> = (0..g.count()).map(|h| if g.bridge_cliff[h] { bridges.across(h) } else { &[] }).collect();

    let count = groups.groups.len();
    let mut out = vec![UNREACHED; count * count];
    out.par_chunks_mut(count.max(1)).enumerate().with_max_len(1).for_each_init(
        || Search { labels: Vec::new(), open: Frontier::default() },
        |search, (group, row)| search.run(g, &steps, &across, &groups.of_hex, (group, &rims[group]), row),
    );
    Ok(out)
}

/// A search's label of a hex: whether it waits in the frontier (the top bit), the media on the way to it (land 1, sea 2), the distance.
/// The frontier orders whole labels, and what is found depends on that order.
const WAITING: u32 = 1 << 31;
const MEDIA: u32 = 28;
const DISTANCE: u32 = (1 << MEDIA) - 1;
const BOTH_MEDIA: u32 = 3;
const FAR: u32 = 65535;

struct Search {
    labels: Vec<u32>,
    open: Frontier,
}

impl Search {
    fn run(
        &mut self,
        g: &Ground,
        steps: &[[u16; 6]],
        across: &[&[usize]],
        group_of: &[u16],
        (group, rim): (usize, &[usize]),
        row: &mut [u32],
    ) {
        let medium = |h: usize| if g.cells[h].is_sea() { 2 } else { 1 };
        let Some(&first) = rim.first() else { return };
        let started = medium(first);
        self.labels.clear();
        self.labels.resize(g.count(), FAR);
        for &h in rim {
            let label = medium(h) << MEDIA;
            self.labels[h] = label;
            self.open.push(label, h as u32);
        }
        row[group] = 0;

        while let Some(h) = self.open.pop() {
            let h = h as usize;
            let label = self.labels[h] & !WAITING;
            self.labels[h] = label;
            let (distance, media) = (label & DISTANCE, label >> MEDIA);
            for d in 0..6 {
                let n = g.around[h][d];
                if n == NONE || steps[h][d] == NO_STEP {
                    continue;
                }

                // A way that has been on land and sea does not go back to what it started on: it would cut across the coast.
                let to = medium(n as usize);
                if media != BOTH_MEDIA || to != started {
                    self.reach(n as usize, distance + u32::from(steps[h][d]), media | to, group_of, row);
                }
            }
            for &n in across[h] {
                self.reach(n, distance + BRIDGE_STEP, media, group_of, row);
            }
        }
    }

    fn reach(&mut self, h: usize, distance: u32, media: u32, group_of: &[u16], row: &mut [u32]) {
        let before = self.labels[h];
        if distance >= before & DISTANCE {
            return;
        }

        let label = WAITING | media << MEDIA | distance;
        self.labels[h] = label;
        if before & WAITING == 0 {
            self.open.push(label, h as u32);
        }
        let best = &mut row[usize::from(group_of[h])];
        *best = distance.min(*best);
    }
}

/// A binary min-heap by the label a hex had when it was added, the left child first of two equals: hexes of one label do come out in
/// the order the file was made with.
#[derive(Default)]
struct Frontier(Vec<(u32, u32)>);

impl Frontier {
    fn push(&mut self, label: u32, h: u32) {
        let mut child = self.0.len();
        self.0.push((label, h));
        while child > 0 {
            let parent = (child - 1) / 2;
            if self.0[parent].0 <= label {
                break;
            }
            self.0[child] = self.0[parent];
            child = parent;
        }
        self.0[child] = (label, h);
    }

    fn pop(&mut self) -> Option<u32> {
        let last = self.0.pop()?;
        let Some(&first) = self.0.first() else { return Some(last.1) };
        let mut parent = 0;
        loop {
            let left = parent * 2 + 1;
            if left >= self.0.len() {
                break;
            }
            let right = left + 1;
            let child = if right < self.0.len() && self.0[right].0 < self.0[left].0 { right } else { left };
            if self.0[child].0 >= last.0 {
                break;
            }
            self.0[parent] = self.0[child];
            parent = child;
        }
        self.0[parent] = last;
        Some(first.1)
    }
}
